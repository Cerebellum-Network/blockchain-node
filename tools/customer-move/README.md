# customer-move

T-6, the move of legacy customer ledgers into the deposit contract (designer r22). It never signs or submits.

- `snapshot --contract <addr> --contract-min <planck>` reads every legacy `DdcCustomers::Ledger` value at the
  finalized head (v7.3.16 layout, decoded by consumed bytes, owner checked against the key), each customer's free
  balance f_c and contract entry (`get_balance`), and computes:
  - S_c: the new-entry storage deposit, priced from the chain's `Contracts::DepositPerItem` / `DepositPerByte`
    (2 items + 65 bytes), or 0 if c already has an entry;
  - M_c = max(0, k·ED + L_c − f_c), where L_c = max(0, frozen − reserved − ED) is the part of c's lock its free
    balance must still cover (pallet-contracts' `check_limit` keeps max(frozen − reserved, ED) + ED);
  - V_c = T_c − S_c − M_c;
  - dust when V_c is below the contract minimum. A customer that is dust only because of L_c is reported as
    "released (balance locked)": T_c stays with it as locked free balance, and no deposit is attempted.

  `--leftover-eds k` defaults to 2 (designer r55), and a smaller k is refused: pallet-contracts 45.0.1
  (`storage/meter.rs` `check_limit`) requires free ≥ V + S + 2·ED for the deposit call.
- `build --label L --members <4 accounts> --threshold 3 --first-signer <member> [--status st.json]` packs the move
  into a few `sudo(utility.batch_all([..]))` calls (T34), written as `batch-L-NN.json` and `batch-L-NN.call.hex`:
  - per customer, in snapshot order: non-dust `sudo_as(pallet, transfer_keep_alive(c, T_c))` then `sudo_as(c,
    Contracts::call(contract, V_c, storage_deposit_limit = S_c, deposit()))`; dust the transfer element only. A
    customer's elements are never split across two batches;
  - each batch stays within 90% of the max extrinsic weight (ref_time and proof_size) and of the max block length,
    measured with the runtime's own `TransactionPaymentCallApi_query_call_info`;
  - each batch file records its elements in order, its call hash, weight and length, and the first signer's
    `Multisig::approve_as_multi(threshold, others, None, call_hash, 0)` with its decode link. The build refuses
    unless the members with the threshold derive the chain's sudo key;
  - `batch_all`, not `batch`: every element is a `sudo_as`, which returns Ok whatever its inner call does (the
    result is only its `Sudo::SudoAsDone` event), so neither variant stops or undoes the batch because of one
    customer. They differ only when a call the sudo key makes itself fails; then `batch_all` undoes the whole batch
    and no element applies, which the read-back shows as "nothing moved" rather than a half-applied batch;
  - with `--status`, only what the read-back shows as not moved is rebuilt: pending customers in full, and a
    deposit-only element for a customer whose transfer landed and whose one deposit failed (the `retry` checks:
    contract balance unchanged, free balance covers V + S + k·ED + L_c). A transfer that landed is never rebuilt.
    The build refuses if any customer is an anomaly, or if the pallet account fell by more than this tool's
    transfers sum to.
- `status` scans finalized blocks from the snapshot block for this tool's calls, sent directly or as the call
  inside `Multisig::as_multi` (matched by exact bytes). Per batch element it reads:
  - its `Sudo::SudoAsDone` result (elements and results are matched in order; their counts must agree);
  - for a successful transfer element, the extrinsic's `Balances::Transfer { from: pallet, to: c, amount }`;
  - a deposit is "landed" when its element succeeded and the contract's `get_balance(c)` at the head rose by V_c
    over the snapshot.
  A batch with no element result at all was undone as a whole and is listed as reverted; nothing in it counts. It
  then classifies each customer as pending, deposited, released, transferred-deposit-failed or anomaly (a second
  transfer, a failed transfer element, a deposit without a transfer, a contract balance that did not rise by V_c),
  and reports the pallet account's drop against Σ T and the Ledger keys left.
- `retry --account c` writes ONE deposit-only call. It requires that c's transfer is final and its only deposit
  failed, that the contract balance is unchanged, and that c's free balance covers V + S + k·ED + L_c, with L_c
  read at the head. A locked customer is refused with a "stays released (balance locked)" reason. A transfer is
  never rebuilt; a second failure leaves c released.
- `check-margin --account c` dry-runs c's deposit from its current balance (c must already hold T) with V from
  k = 1 and from k = 2, and names the dispatch error. This is the negative control for the margin.
- `status` also lists deposited customers whose free balance is not max(f_c, 2·ED + L_c).
- `finish` refuses until every customer is deposited or released, then writes
  `sudo(System::kill_prefix(Ledger prefix, count))`.

The examples (`setup_local`, `submit_local`, `double_submit`) are for local test nets only.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
