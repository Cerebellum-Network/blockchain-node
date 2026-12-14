//! The comparisons between a capture before E (or before T-6) and one after. Pure: JSON in, mismatches out.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as J;

pub type Items = BTreeMap<String, Entry>;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
	/// Decoded with the runtime live at capture time.
	pub value: J,
	pub raw: String,
}

/// Paths (dot-separated) present in `a` but not in `b`.
pub fn missing_paths(a: &J, b: &J, prefix: &str, out: &mut BTreeSet<String>) {
	if let (J::Object(x), J::Object(y)) = (a, b) {
		for (k, v) in x {
			let p = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
			match y.get(k) {
				None => {
					out.insert(p);
				},
				Some(w) => missing_paths(v, w, &p, out),
			}
		}
	}
}

/// Paths present in both whose leaf values differ.
pub fn changed_paths(a: &J, b: &J, prefix: &str, out: &mut BTreeSet<String>) {
	match (a, b) {
		(J::Object(x), J::Object(y)) => {
			for (k, v) in x {
				if let Some(w) = y.get(k) {
					let p = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
					changed_paths(v, w, &p, out);
				}
			}
		},
		_ => {
			if a != b {
				out.insert(prefix.to_string());
			}
		},
	}
}

fn get<'a>(v: &'a J, path: &str) -> Option<&'a J> {
	path.split('.').try_fold(v, |v, k| v.get(k))
}

pub struct Report {
	pub checks: usize,
	pub mismatches: Vec<String>,
}

impl Report {
	fn new() -> Self {
		Report { checks: 0, mismatches: Vec::new() }
	}

	fn expect(&mut self, ok: bool, what: impl FnOnce() -> String) {
		self.checks += 1;
		if !ok {
			self.mismatches.push(what());
		}
	}
}

/// Every pre entry is still there, with exactly `removed` paths gone, exactly `added` paths new, nothing changed;
/// `added_values` pins the value of an added path.
pub fn same_but(
	r: &mut Report,
	item: &str,
	pre: &Items,
	post: &Items,
	removed: &[&str],
	added: &[(&str, J)],
) {
	r.expect(pre.keys().eq(post.keys()), || {
		format!("{item}: key sets differ ({} before, {} after)", pre.len(), post.len())
	});
	for (k, a) in pre {
		let Some(b) = post.get(k) else { continue };
		let (mut gone, mut new, mut changed) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
		missing_paths(&a.value, &b.value, "", &mut gone);
		missing_paths(&b.value, &a.value, "", &mut new);
		changed_paths(&a.value, &b.value, "", &mut changed);
		let want_gone: BTreeSet<String> = removed.iter().map(|s| s.to_string()).collect();
		let want_new: BTreeSet<String> = added.iter().map(|(p, _)| p.to_string()).collect();
		r.expect(gone == want_gone, || {
			format!("{item} {k}: removed {gone:?}, expected {want_gone:?}")
		});
		r.expect(new == want_new, || format!("{item} {k}: added {new:?}, expected {want_new:?}"));
		r.expect(changed.is_empty(), || format!("{item} {k}: changed {changed:?}"));
		for (p, v) in added {
			r.expect(get(&b.value, p) == Some(v), || {
				format!("{item} {k}: {p} = {:?}, expected {v}", get(&b.value, p))
			});
		}
	}
}

/// Session keys: each post value is 5 keys whose first four are byte-identical to the 4-key pre value.
pub fn session_keys(r: &mut Report, item: &str, pre: &Items, post: &Items) {
	r.expect(pre.keys().eq(post.keys()), || {
		format!("{item}: key sets differ ({} before, {} after)", pre.len(), post.len())
	});
	for (k, a) in pre {
		let Some(b) = post.get(k) else { continue };
		let (a, b) = (
			hex::decode(a.raw.trim_start_matches("0x")).unwrap_or_default(),
			hex::decode(b.raw.trim_start_matches("0x")).unwrap_or_default(),
		);
		r.expect(a.len() == 128 && b.len() == 160 && b[..128] == a[..], || {
			format!(
				"{item} {k}: {} -> {} bytes, first 128 equal: {}",
				a.len(),
				b.len(),
				b.len() >= 128 && a.len() == 128 && b[..128] == a[..]
			)
		});
	}
}

/// QueuedKeys is one Vec<(validator, keys)>: each element's keys grow from 4 to 5 with the first four kept.
pub fn queued_keys(r: &mut Report, pre: Option<&Entry>, post: Option<&Entry>) {
	let (Some(a), Some(b)) = (pre, post) else {
		r.expect(false, || "Session.QueuedKeys missing in a capture".into());
		return;
	};
	let (a, b) = (
		hex::decode(a.raw.trim_start_matches("0x")).unwrap_or_default(),
		hex::decode(b.raw.trim_start_matches("0x")).unwrap_or_default(),
	);
	let split = |v: &[u8], keys: usize| -> Option<Vec<Vec<u8>>> {
		let (n, off) = compact_len(v)?;
		let item = 32 + 32 * keys;
		(v.len() == off + n * item).then(|| v[off..].chunks(item).map(|c| c.to_vec()).collect())
	};
	match (split(&a, 4), split(&b, 5)) {
		(Some(x), Some(y)) => {
			r.expect(x.len() == y.len(), || {
				format!("QueuedKeys: {} entries before, {} after", x.len(), y.len())
			});
			for (i, (p, q)) in x.iter().zip(y.iter()).enumerate() {
				r.expect(q[..32 + 128] == p[..], || {
					format!("QueuedKeys[{i}]: validator or first four keys changed")
				});
			}
		},
		_ => r.expect(false, || {
			format!(
				"QueuedKeys: not 4-key before ({} bytes) and 5-key after ({} bytes)",
				a.len(),
				b.len()
			)
		}),
	}
}

fn compact_len(v: &[u8]) -> Option<(usize, usize)> {
	let b = *v.first()?;
	Some(match b & 3 {
		0 => ((b >> 2) as usize, 1),
		1 => ((u16::from_le_bytes([v[0], *v.get(1)?]) >> 2) as usize, 2),
		2 => ((u32::from_le_bytes([v[0], *v.get(1)?, *v.get(2)?, *v.get(3)?]) >> 2) as usize, 4),
		_ => return None,
	})
}

/// Cluster protocol params: shares, bond and delays carried; the seven cost fields zero after E (or equal to the
/// owner's ruling after T-10, when `costs` is given).
pub fn protocol_params(
	r: &mut Report,
	pre: &Items,
	post: &Items,
	costs: Option<&BTreeMap<String, String>>,
) {
	const CARRIED: &[&str] = &[
		"treasury_share",
		"validators_share",
		"cluster_reserve_share",
		"storage_bond_size",
		"storage_chill_delay",
		"storage_unbonding_delay",
	];
	const COSTS: &[&str] = &[
		"cost_per_mb_stored",
		"cost_per_mb_streamed",
		"cost_per_put_request",
		"cost_per_get_request",
		"cost_per_gpu_unit",
		"cost_per_cpu_unit",
		"cost_per_ram_unit",
	];
	r.expect(pre.keys().eq(post.keys()), || "ClustersGovParams: cluster sets differ".into());
	for (k, a) in pre {
		let Some(b) = post.get(k) else { continue };
		for f in CARRIED {
			r.expect(a.value.get(f).is_some() && a.value.get(f) == b.value.get(f), || {
				format!("ClustersGovParams {k}: {f} {:?} -> {:?}", a.value.get(f), b.value.get(f))
			});
		}
		for f in COSTS {
			let want = costs.and_then(|c| c.get(*f)).cloned().unwrap_or_else(|| "0".into());
			r.expect(b.value.get(f) == Some(&J::String(want.clone())), || {
				format!("ClustersGovParams {k}: {f} = {:?}, expected {want}", b.value.get(f))
			});
		}
	}
}

/// Holds: the decoded holds (reasons by NAME) are unchanged; for every DelegatedStaking hold the reason's first
/// byte moved from `from` to `to`.
pub fn holds(r: &mut Report, pre: &Items, post: &Items, from: u8, to: u8) {
	let mut moved = 0usize;
	let is_delegated = |h: &J| {
		h.get("id").and_then(|id| id.get("variant")).and_then(|v| v.as_str())
			== Some("DelegatedStaking")
	};
	for (k, a) in pre {
		// Only accounts holding a DelegatedStaking hold before: other holds change with ordinary activity.
		if !a.value.as_array().is_some_and(|hs| hs.iter().any(is_delegated)) {
			continue;
		}
		let Some(b) = post.get(k) else {
			r.expect(false, || format!("Balances.Holds {k}: gone after"));
			continue;
		};
		r.expect(a.value == b.value, || format!("Balances.Holds {k}: decoded holds changed"));
		let (x, y) = (
			hex::decode(a.raw.trim_start_matches("0x")).unwrap_or_default(),
			hex::decode(b.raw.trim_start_matches("0x")).unwrap_or_default(),
		);
		let names = a.value.as_array().cloned().unwrap_or_default();
		let reasons = |v: &[u8]| -> Vec<u8> {
			// BoundedVec<IdAmount { id: RuntimeHoldReason (2 bytes: pallet, variant), amount: u128 }>.
			compact_len(v)
				.map(|(n, off)| (0..n).filter_map(|i| v.get(off + i * 18).copied()).collect())
				.unwrap_or_default()
		};
		let (rx, ry) = (reasons(&x), reasons(&y));
		for (i, h) in names.iter().enumerate() {
			if is_delegated(h) {
				moved += 1;
				r.expect(rx.get(i) == Some(&from) && ry.get(i) == Some(&to), || {
					format!(
						"Balances.Holds {k}[{i}]: DelegatedStaking reason byte {:?} -> {:?}",
						rx.get(i),
						ry.get(i)
					)
				});
			}
		}
	}
	r.expect(moved > 0, || "Balances.Holds: no DelegatedStaking hold seen before".into());
}

/// T-6 per customer (designer r22/r55). The storage deposit is held on the CONTRACT's account, so per customer:
/// the contract balance rises by V ≥ the contract minimum, c's free balance rises by exactly M = max(0, 2·ED − f),
/// and S = T − V − M equals the new-entry deposit (no prior entry) or 0. Dust (no contract change): free rises by
/// T. The pallet account falls by Σ T.
pub struct Customer {
	pub account: String,
	pub t: u128,
	pub free: (u128, u128),
	pub contract: (Option<u128>, Option<u128>),
}

pub struct Rules {
	pub contract_min: u128,
	pub ed: u128,
	pub new_entry_deposit: u128,
	pub leftover_eds: u128,
}

pub fn customers(r: &mut Report, cs: &[Customer], rules: &Rules, pallet_drop: u128) {
	let mut sum_t = 0u128;
	for c in cs {
		sum_t += c.t;
		let rise_c = c.contract.1.unwrap_or(0) as i128 - c.contract.0.unwrap_or(0) as i128;
		let rise_f = c.free.1 as i128 - c.free.0 as i128;
		if c.contract.1 == c.contract.0 {
			r.expect(rise_f == c.t as i128, || {
				format!(
					"customer {} (dust or released): free {rise_f:+}, expected +{}",
					c.account, c.t
				)
			});
			continue;
		}
		let m = (rules.leftover_eds * rules.ed).saturating_sub(c.free.0) as i128;
		let s_want = if c.contract.0.is_none() { rules.new_entry_deposit } else { 0 } as i128;
		let s = c.t as i128 - rise_c - rise_f;
		r.expect(rise_c >= rules.contract_min as i128, || {
			format!("customer {}: contract {rise_c:+} below the minimum", c.account)
		});
		r.expect(rise_f == m, || {
			format!("customer {}: free {rise_f:+}, expected M = {m}", c.account)
		});
		r.expect(s == s_want, || {
			format!("customer {}: S = T - V - M = {s}, expected {s_want}", c.account)
		});
	}
	r.expect(pallet_drop == sum_t, || {
		format!("pallet account fell by {pallet_drop}, sum T {sum_t}")
	});
}

pub fn versions(r: &mut Report, post: &BTreeMap<String, u16>, want: &[(&str, u16)]) {
	for (p, v) in want {
		r.expect(post.get(*p) == Some(v), || {
			format!("{p} storage version {:?}, expected {v}", post.get(*p))
		});
	}
}

pub fn absent(r: &mut Report, post: &BTreeMap<String, Items>, items: &[&str]) {
	for i in items {
		let n = post.get(*i).map_or(0, |x| x.len());
		r.expect(n == 0, || format!("{i}: {n} entries left"));
	}
}

pub fn new_report() -> Report {
	Report::new()
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn items(v: &[(&str, J, &str)]) -> Items {
		v.iter()
			.map(|(k, j, raw)| (k.to_string(), Entry { value: j.clone(), raw: raw.to_string() }))
			.collect()
	}

	#[test]
	fn a_storage_node_that_only_lost_domain_and_ssl_passes_and_any_other_change_fails() {
		let pre = items(&[(
			"n1",
			json!({"pub_key": "a", "props": {"host": "h", "domain": "d", "ssl": true, "http_port": "1"}}),
			"",
		)]);
		let ok =
			items(&[("n1", json!({"pub_key": "a", "props": {"host": "h", "http_port": "1"}}), "")]);
		let mut r = new_report();
		same_but(&mut r, "nodes", &pre, &ok, &["props.domain", "props.ssl"], &[]);
		assert!(r.mismatches.is_empty(), "{:?}", r.mismatches);
		let bad =
			items(&[("n1", json!({"pub_key": "a", "props": {"host": "x", "http_port": "1"}}), "")]);
		let mut r = new_report();
		same_but(&mut r, "nodes", &pre, &bad, &["props.domain", "props.ssl"], &[]);
		assert_eq!(r.mismatches.len(), 1);
	}

	#[test]
	fn a_cluster_gains_last_paid_era_zero_and_nothing_else() {
		let pre =
			items(&[("c", json!({"cluster_id": "x", "status": {"variant": "Activated"}}), "")]);
		let post = items(&[(
			"c",
			json!({"cluster_id": "x", "status": {"variant": "Activated"}, "last_paid_era": "0"}),
			"",
		)]);
		let mut r = new_report();
		same_but(&mut r, "clusters", &pre, &post, &[], &[("last_paid_era", json!("0"))]);
		assert!(r.mismatches.is_empty());
		let post = items(&[(
			"c",
			json!({"cluster_id": "x", "status": {"variant": "Activated"}, "last_paid_era": "5"}),
			"",
		)]);
		let mut r = new_report();
		same_but(&mut r, "clusters", &pre, &post, &[], &[("last_paid_era", json!("0"))]);
		assert_eq!(r.mismatches.len(), 1);
	}

	#[test]
	fn session_keys_must_grow_by_one_key_keeping_the_first_four() {
		let a = format!("0x{}", "11".repeat(128));
		let good = format!("0x{}{}", "11".repeat(128), "22".repeat(32));
		let bad = format!("0x{}{}", "33".repeat(128), "22".repeat(32));
		let mut r = new_report();
		session_keys(
			&mut r,
			"NextKeys",
			&items(&[("s", J::Null, &a)]),
			&items(&[("s", J::Null, &good)]),
		);
		assert!(r.mismatches.is_empty());
		session_keys(
			&mut r,
			"NextKeys",
			&items(&[("s", J::Null, &a)]),
			&items(&[("s", J::Null, &bad)]),
		);
		session_keys(
			&mut r,
			"NextKeys",
			&items(&[("s", J::Null, &a)]),
			&items(&[("s", J::Null, &a)]),
		);
		assert_eq!(r.mismatches.len(), 2);
	}

	#[test]
	fn protocol_params_carry_shares_and_zero_the_costs() {
		let pre = items(&[(
			"c",
			json!({"treasury_share": "1", "validators_share": "2", "cluster_reserve_share": "3", "storage_bond_size": "4", "storage_chill_delay": "5", "storage_unbonding_delay": "6", "unit_per_mb_stored": "9"}),
			"",
		)]);
		let mut post_v = json!({"treasury_share": "1", "validators_share": "2", "cluster_reserve_share": "3", "storage_bond_size": "4", "storage_chill_delay": "5", "storage_unbonding_delay": "6"});
		for f in [
			"cost_per_mb_stored",
			"cost_per_mb_streamed",
			"cost_per_put_request",
			"cost_per_get_request",
			"cost_per_gpu_unit",
			"cost_per_cpu_unit",
			"cost_per_ram_unit",
		] {
			post_v[f] = json!("0");
		}
		let mut r = new_report();
		protocol_params(&mut r, &pre, &items(&[("c", post_v.clone(), "")]), None);
		assert!(r.mismatches.is_empty(), "{:?}", r.mismatches);
		post_v["cost_per_mb_stored"] = json!("9");
		let mut r = new_report();
		protocol_params(&mut r, &pre, &items(&[("c", post_v, "")]), None);
		assert_eq!(r.mismatches.len(), 1);
	}

	#[test]
	fn a_delegated_staking_hold_must_move_from_52_to_53_with_everything_else_equal() {
		let raw = |pallet: u8| {
			format!("0x04{}{}", hex::encode([pallet, 0]), hex::encode(5u128.to_le_bytes()))
		};
		let v = json!([{"id": {"variant": "DelegatedStaking", "values": [{"variant": "StakingDelegation"}]}, "amount": "5"}]);
		let pre = items(&[("a", v.clone(), &raw(52))]);
		let mut r = new_report();
		holds(&mut r, &pre, &items(&[("a", v.clone(), &raw(53))]), 52, 53);
		assert!(r.mismatches.is_empty(), "{:?}", r.mismatches);
		let mut r = new_report();
		holds(&mut r, &pre, &items(&[("a", v, &raw(52))]), 52, 53);
		assert_eq!(r.mismatches.len(), 1);
	}

	#[test]
	fn the_customer_identity_holds_for_deposits_and_dust_and_catches_a_shortfall() {
		let rules = Rules { contract_min: 10, ed: 10, new_entry_deposit: 42, leftover_eds: 2 };
		let cs = vec![
			// f 20 >= 2·ED: M = 0, V = 58, S = 42.
			Customer { account: "a".into(), t: 100, free: (20, 20), contract: (None, Some(58)) },
			// f 0: M = 20, V = 38, S = 42.
			Customer { account: "b".into(), t: 100, free: (0, 20), contract: (None, Some(38)) },
			// existing entry: S = 0.
			Customer {
				account: "e".into(),
				t: 30,
				free: (400, 400),
				contract: (Some(20), Some(50)),
			},
			Customer { account: "d".into(), t: 10, free: (0, 10), contract: (None, None) },
		];
		let mut r = new_report();
		customers(&mut r, &cs, &rules, 240);
		assert!(r.mismatches.is_empty(), "{:?}", r.mismatches);
		let short = vec![Customer {
			account: "a".into(),
			t: 100,
			free: (20, 19),
			contract: (None, Some(58)),
		}];
		let mut r = new_report();
		customers(&mut r, &short, &rules, 100);
		assert_eq!(r.mismatches.len(), 2, "{:?}", r.mismatches);
	}
}
