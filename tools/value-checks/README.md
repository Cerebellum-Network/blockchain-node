# value-checks

T-7: capture the values the upgrade's acceptance tests name, then compare a capture from before with one from
after. Read-only.

- `capture --rpc <url> [--contract <addr>] [--accounts-from <earlier capture>] --out <file>` records, at the
  finalized head:
  - every entry of the items below, as raw bytes plus a JSON decoding made with the runtime live at that moment
    (so a pre-E capture uses pre-E types);
  - the raw key count of each item's prefix (absence is proven by keys, not metadata);
  - the storage versions of DdcNodes, DdcClusters, DdcCustomers and DdcPayouts;
  - per legacy customer: T, the free balance and, with `--contract`, the contract balance.

  The items are: `Session.NextKeys`, `Session.QueuedKeys`, `DdcNodes.StorageNodes`, `DdcClusters.Clusters`,
  `DdcClusters.ClustersGovParams`, the four legacy `DdcPayouts` billing items, `Balances.Holds` and
  `DdcCustomers.Ledger`.
- `compare --stage e` (E−1 vs after E):
  - BN-1: each session key set grows from 4 to 5 keys with the first four byte-identical, for NextKeys and every
    QueuedKeys element;
  - BN-2: each storage node differs only by losing `props.domain` and `props.ssl`;
  - BN-3: each cluster only gains `last_paid_era = 0`; the protocol params keep shares, bond and delays, and the
    seven `cost_per_*` are 0 (or equal the owner's ruling with `--costs` after T-10);
  - versions 3/7/5/8;
  - BN-5: the four legacy billing items have no keys left; `--archive` writes the pre-capture
    `DebtorCustomers`/`OwingProviders` (D8);
  - BN-6: every DelegatedStaking hold keeps its decoded value while its reason byte moves 52 → 53.
- `compare --stage t6` (before vs after the customer move): for each customer the contract balance rises by
  V ≥ the minimum, the free balance rises by exactly M = max(0, 2·ED − f), and S = T − V − M equals the
  new-entry deposit or 0. Dust customers gain T as free balance. The pallet account falls by Σ T.

A report with zero mismatches passes.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
