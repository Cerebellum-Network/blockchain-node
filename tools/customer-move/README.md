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
- `build` writes one call per customer:
  - non-dust: `sudo(utility.batch_all([sudo_as(pallet, transfer_keep_alive(c, T_c)), sudo_as(c,
    Contracts::call(contract, V_c, storage_deposit_limit = S_c, deposit()))]))`;
  - dust: the transfer element only.
- `status` scans finalized blocks for those exact call bytes and classifies each customer as pending,
  deposited, released, transferred-deposit-failed or anomaly (a second transfer, a failed transfer element, a
  deposit without a transfer, a contract balance that did not rise by V_c). It also reports the pallet account's
  drop against Σ T, and the Ledger keys left.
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
