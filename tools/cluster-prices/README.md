# cluster-prices

T-10: the owner-ruled cluster prices, as `sudo(DdcClustersGov::update_cluster_protocol(cluster, params))`. The params
are the LIVE `DdcClusters::ClustersGovParams(cluster)` with ONLY the seven `cost_per_*` fields replaced; the call
replaces the whole struct. It never signs or submits.

- `encode --rpc <url> --cluster-id <id> --prices <json> --out <file>`:
  - The prices file must name exactly the seven cost fields, each an integer as a string.
  - The new params must differ from the live ones in exactly the ruled fields that change.
  - `--also-change name=value` adds an eighth change, as a negative control; it is refused.
- `readback --rpc <url> --cluster-id <id> --prices <json> --before <hash> --after <hash> --out <file>` checks:
  - the field-by-field diff is exactly the ruled fields;
  - each field equals the ruling;
  - the `after` block holds `DdcClusters::ClusterProtocolParamsSet` for the cluster.

The examples (`setup_local`, `submit_local`) are for local test nets only.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
