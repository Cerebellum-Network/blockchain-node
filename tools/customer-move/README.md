# customer-move

T-6, the move of legacy customer ledgers into the deposit contract (designer r22). It never signs or submits.

- `snapshot --contract <addr> --contract-min <planck>` reads every legacy `DdcCustomers::Ledger` value at the
  finalized head (v7.3.16 layout, decoded by consumed bytes, owner checked against the key), each customer's free
  balance f_c and contract entry (`get_balance`), and computes:
  - S_c: the new-entry storage deposit, priced from the chain's `Contracts::DepositPerItem` / `DepositPerByte`
    (2 items + 65 bytes), or 0 if c already has an entry;
  - M_c = max(0, k·ED − f_c);
  - V_c = T_c − S_c − M_c;
  - dust when V_c is below the contract minimum.

  `--leftover-eds k` defaults to 1, as r22 specifies. pallet-contracts 45.0.1 (`storage/meter.rs`
  `check_limit`) requires free ≥ V + S + 2·ED for the deposit call, so with k = 1 a customer left with less than
  2·ED fails its deposit. See the PR.
- `build` writes one call per customer:
  - non-dust: `sudo(utility.batch_all([sudo_as(pallet, transfer_keep_alive(c, T_c)), sudo_as(c,
    Contracts::call(contract, V_c, storage_deposit_limit = S_c, deposit()))]))`;
  - dust: the transfer element only.
- `status` scans finalized blocks for those exact call bytes and classifies each customer as pending,
  deposited, released, transferred-deposit-failed or anomaly (a second transfer, a failed transfer element, a
  deposit without a transfer, a contract balance that did not rise by V_c). It also reports the pallet account's
  drop against Σ T, and the Ledger keys left.
- `retry --account c` writes ONE deposit-only call. It requires that c's transfer is final and its only deposit
  failed, that the contract balance is unchanged, and that c's free balance covers V + S + k·ED. A transfer is
  never rebuilt; a second failure leaves c released.
- `finish` refuses until every customer is deposited or released, then writes
  `sudo(System::kill_prefix(Ledger prefix, count))`.

The examples (`setup_local`, `submit_local`, `double_submit`) are for local test nets only.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
