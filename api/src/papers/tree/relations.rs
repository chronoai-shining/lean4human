//! Compute relations within one authorized, pinned snapshot. Callers resolve
//! cross-work keys before this step and exclude any unreadable records.
use super::*;
use crate::publication_policy::paper_relations::{premise, Premise};

// verus-boundary b95efb4e9a27c6102921f48eb175a3d0ae7a5b68f4a98b9e5f7a4d350443d159 Decodes the tree disposition into the existing Paper validators for Lean permalinks, public IDs, and creation material.
pub(super) fn validate_evidence(point: &Value, path: &str) -> std::result::Result<(), JsonError> {
    let error = |field: &str, hint: &str| inventory_error(&format!("{path}/{field}"), hint);
    let kind: DispositionKind = serde_json::from_value(point["disposition"].clone())
        .map_err(|_| error("disposition", "Choose a Paper disposition."))?;
    let evidence = &point["evidence"];
    if !evidence.is_null()
        && !evidence.as_object().is_some_and(|fields| {
            fields.keys().all(|name| {
                matches!(
                    name.as_str(),
                    "target" | "leanDeclaration" | "searchEvidence"
                )
            })
        })
    {
        return Err(error(
            "evidence",
            "Use target, leanDeclaration and searchEvidence for Lean evidence.",
        ));
    }
    if kind == DispositionKind::External {
        let text = |name: &str| evidence[name].as_str().map(str::to_owned);
        let disposition = Disposition {
            kind,
            target: text("target"),
            lean_declaration: text("leanDeclaration"),
            search_evidence: text("searchEvidence").unwrap_or_default(),
            reason: point["reason"].as_str().unwrap_or_default().to_owned(),
            publication: None,
            proposal: None,
        };
        disposition.validate().map_err(|(field, hint)| {
            if field == "reason" {
                error(field, hint)
            } else {
                error(&format!("evidence/{field}"), hint)
            }
        })?;
    } else {
        if !evidence["target"].is_null() || !evidence["leanDeclaration"].is_null() {
            return Err(error(
                "evidence",
                "Only external Lean results have a target and declaration.",
            ));
        }
        if !evidence["searchEvidence"].is_null()
            && !evidence["searchEvidence"]
                .as_str()
                .is_some_and(|s| checked_text(s, 4096))
        {
            return Err(error(
                "evidence/searchEvidence",
                "Provide nonblank search evidence up to 4096 UTF-8 bytes.",
            ));
        }
    }
    if kind == DispositionKind::Local {
        if !point["problemId"].as_str().is_some_and(problem_ids::valid) {
            return Err(error("problemId", "Provide a Lean4Human problem ID."));
        }
    } else if !point["problemId"].is_null() {
        return Err(error(
            "problemId",
            "Only local points specify a problem ID.",
        ));
    }
    if kind == DispositionKind::Derived
        && !point["derive"].as_array().is_some_and(|a| !a.is_empty())
    {
        return Err(error("derive", "Provide at least one premise key."));
    }
    if (!point["publication"].is_null() || !point["proposal"].is_null())
        && (kind != DispositionKind::Create
            || !point["publication"].is_object()
            || !point["proposal"].is_object())
    {
        return Err(error(
            "publication",
            "Only create points may provide a publication and proposal together.",
        ));
    }
    Ok(())
}

#[derive(Default)]
struct Relations<'a> {
    derive: Vec<&'a str>,
    cite: Vec<&'a str>,
    used_by: Vec<&'a str>,
    cited_by: Vec<&'a str>,
    missing: Vec<usize>,
    active: bool,
    pending: bool,
    digest: Option<String>,
}

// verus-boundary 318afe8a7a7238a30c01ae7a60d91b565673af230c9d31621375eedebbeb2808 Indexes a fixed view by stable keys, maps DFS frames to premise decisions, and serializes only visible forward and reverse edges.
pub(super) fn analyze(points: &[Value]) -> std::result::Result<Value, JsonError> {
    let mut index = BTreeMap::new();
    let mut keys = Vec::with_capacity(points.len());
    for (i, point) in points.iter().enumerate() {
        let key = point["key"]
            .as_str()
            .ok_or_else(|| inventory_error(&format!("/points/{i}/key"), "Missing point key."))?;
        if index.insert(key, i).is_some() {
            return Err(inventory_error(
                &format!("/points/{i}/key"),
                "Duplicate point key in this version.",
            ));
        }
        keys.push(key);
    }
    let mut graph: Vec<Relations<'_>> = (0..points.len()).map(|_| Relations::default()).collect();
    for (i, point) in points.iter().enumerate() {
        for field in ["derive", "cite"] {
            let mut seen = HashSet::new();
            for (j, target) in point[field].as_array().into_iter().flatten().enumerate() {
                let Some(key) = target.as_str().filter(|k| seen.insert(*k)) else {
                    return Err(inventory_error(
                        &format!("/points/{i}/{field}/{j}"),
                        "Use a distinct point key for each edge.",
                    ));
                };
                if field == "derive" {
                    graph[i].derive.push(key);
                    if let Some(&to) = index.get(key) {
                        graph[to].used_by.push(keys[i]);
                    }
                } else if let Some(&to) = index.get(key) {
                    graph[i].cite.push(key);
                    graph[to].cited_by.push(keys[i]);
                }
            }
        }
    }
    // Materialize each digest once, after its premises. A deep chain of
    // chapters must not consume a Rust stack frame per Point.
    for start in 0..points.len() {
        if graph[start].digest.is_some() {
            continue;
        }
        let mut stack = vec![(start, 0)];
        graph[start].active = true;
        while let Some(&(i, j)) = stack.last() {
            if let Some(key) = graph[i].derive.get(j) {
                let to = index.get(key).copied();
                let target = to.map(|k| &graph[k]);
                match premise(
                    to.is_some(),
                    target.is_some_and(|v| v.active),
                    target.and_then(|v| v.digest.as_ref().map(|_| v.pending)),
                ) {
                    Premise::Missing => {
                        graph[i].missing.push(j);
                        graph[i].pending = true;
                    }
                    Premise::Cycle => {
                        let mut error = inventory_error(
                            &format!("/points/{i}/derive/{j}"),
                            "This derivation closes a cycle.",
                        );
                        let cycle: Vec<_> = stack
                            .iter()
                            .skip_while(|(k, _)| Some(*k) != to)
                            .map(|(k, _)| *k)
                            .chain(to)
                            .collect();
                        error.1 .0["cycle"] = json!(cycle);
                        return Err(error);
                    }
                    Premise::Visit => {
                        let k = to.expect("known premise");
                        graph[k].active = true;
                        stack.push((k, 0));
                        continue;
                    }
                    Premise::Resolved(pending) => graph[i].pending |= pending,
                }
                stack.last_mut().unwrap().1 += 1;
                continue;
            }
            let point = &points[i];
            let premises: Vec<_> = graph[i]
                .derive
                .iter()
                .map(|key| {
                    (
                        *key,
                        index.get(key).and_then(|&k| graph[k].digest.as_deref()),
                    )
                })
                .collect();
            // Only mathematical content, disposition evidence and premise
            // digests propagate. Bibliography and transport metadata do not.
            let material = json!([
                point["key"],
                point["node"],
                point["locator"],
                point["form"],
                point["statement"],
                point["assumptions"],
                point["quote"],
                point["origin"],
                point["disposition"],
                point["reason"],
                point["problemId"],
                point["evidence"],
                point["publication"],
                point["proposal"],
                premises
            ]);
            graph[i].digest = Some(auth::sha256(&material.to_string()));
            graph[i].active = false;
            stack.pop();
        }
    }
    let mut by_key = serde_json::Map::new();
    let mut pending = Vec::new();
    for (i, r) in graph.into_iter().enumerate() {
        if r.pending {
            pending.push(keys[i]);
        }
        let visible: Vec<_> = r
            .derive
            .into_iter()
            .filter(|key| index.contains_key(key))
            .collect();
        by_key.insert(
            keys[i].to_owned(),
            json!({
                "node":points[i]["node"], "locator":points[i]["locator"],
                "derive":visible, "cite":r.cite, "usedBy":r.used_by, "citedBy":r.cited_by,
                "pending":r.pending, "missing":r.missing, "digest":r.digest,
            }),
        );
    }
    Ok(json!({"byKey":by_key,"pending":pending}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cases() -> Value {
        serde_json::from_str(include_str!("../../../../spec/paper-tree-cases.json")).unwrap()
    }

    fn points(case: &Value) -> Vec<Value> {
        let mut items = Vec::new();
        for (key, node) in [("A", "1"), ("B", "3"), ("C", "7"), ("D", "11")] {
            let mut point = cases()["point"].clone();
            point["key"] = json!(key);
            point["node"] = json!(node);
            for name in ["derive", "cite"] {
                let targets: Vec<_> = case[name]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|pair| pair[0] == key)
                    .map(|pair| &pair[1])
                    .collect();
                point[name] = json!(targets);
            }
            items.push(point);
        }
        items
    }

    #[test]
    fn fixed_graphs_distinguish_missing_premises_cycles_and_citations() {
        for case in cases()["relations"].as_array().unwrap() {
            let result = analyze(&points(case));
            if case["expected"] == "reject" {
                let (_, Json(error)) = result.unwrap_err();
                assert_eq!(error["cycle"], json!([0, 1, 0]));
                assert_eq!(error["path"], "/points/1/derive/0");
                continue;
            }
            let result = result.unwrap();
            if case["expected"] == "pending" {
                assert_eq!(result["pending"], json!(["B"]));
                assert_eq!(result["byKey"]["B"]["missing"], json!([0]));
            } else {
                assert_eq!(result["pending"], json!([]));
            }
            let by_key = &result["byKey"];
            if case["case"] == "diamond" {
                assert_eq!(by_key["A"]["usedBy"], json!(["B", "C"]));
                assert_eq!(by_key["D"]["derive"], json!(["B", "C"]));
            } else if case["case"] == "mutual-citation" {
                assert_eq!(by_key["A"]["citedBy"], json!(["B"]));
                assert_eq!(by_key["A"]["cite"], json!(["B"]));
                assert_eq!(by_key["B"]["usedBy"], json!([]));
            }
        }
    }

    #[test]
    fn cycle_paths_exclude_the_non_cyclic_prefix_and_reject_independent_edits_merged_together() {
        let mut items = points(&cases()["relations"][0]);
        items[0]["derive"] = json!(["B"]);
        items[1]["derive"] = json!(["C"]);
        items[2]["derive"] = json!([]);
        assert!(analyze(&items).is_ok());
        let mut other = items.clone();
        other[1]["derive"] = json!([]);
        other[2]["derive"] = json!(["B"]);
        assert!(analyze(&other).is_ok());
        items[2]["derive"] = other[2]["derive"].clone();
        let (_, Json(error)) = analyze(&items).unwrap_err();
        assert_eq!(error["cycle"], json!([1, 2, 1]));
        items[2]["derive"] = json!(["C"]);
        let (_, Json(error)) = analyze(&items).unwrap_err();
        assert_eq!(error["cycle"], json!([2, 2]));
        items[2]["derive"] = json!([]);
        items[2]["key"] = json!("B");
        assert!(analyze(&items).is_err());
    }

    #[test]
    fn changing_a_shared_premise_invalidates_exactly_the_derivation_closure() {
        let mut items = points(&cases()["relations"][0]);
        let before = analyze(&items).unwrap();
        items[1]["assumptions"] = json!("n > 0");
        let after = analyze(&items).unwrap();
        items[1]["cite"] = json!(["C"]);
        let cited = analyze(&items).unwrap();
        for key in ["A", "B", "C", "D"] {
            assert_eq!(
                before["byKey"][key]["digest"] != after["byKey"][key]["digest"],
                matches!(key, "B" | "D")
            );
            assert_eq!(after["byKey"][key]["digest"], cited["byKey"][key]["digest"]);
        }
        items[1]["derive"] = json!(["unreadable"]);
        let hidden = analyze(&items).unwrap();
        assert_eq!(hidden["pending"], json!(["B", "D"]));
        assert!(!hidden.to_string().contains("unreadable"));
        items.push(json!({"key":"unreadable","node":"12","locator":"Q1"}));
        assert_eq!(analyze(&items).unwrap()["pending"], json!([]));
    }

    #[test]
    fn same_local_problem_keeps_both_locations_without_exporting_private_fields() {
        let mut items = points(&cases()["relations"][0]);
        let id = &cases()["observation"]["problems"][0]["id"];
        for point in items.iter_mut().take(2) {
            point["disposition"] = json!("local");
            point["problemId"] = id.clone();
            validate_evidence(point, "/points/0").unwrap();
        }
        let view = analyze(&items).unwrap();
        assert_eq!(view["byKey"]["A"]["node"], "1");
        assert_eq!(view["byKey"]["B"]["node"], "3");
        assert!(!view.to_string().contains(id.as_str().unwrap()));
        assert!(!view.to_string().contains("statement"));
        items[0]["problemId"] = json!("bad");
        assert!(validate_evidence(&items[0], "/points/0").is_err());
    }

    #[test]
    fn external_lean_requires_source_lines_at_a_commit_and_a_named_declaration() {
        let mut point = cases()["point"].clone();
        point["disposition"] = json!("external");
        point["evidence"] = json!({
            "target":format!("https://github.com/owner/repo/blob/{}/P.lean#L4-L12","a".repeat(40)),
            "leanDeclaration":"Nat.add_zero",
            "searchEvidence":"Compared Nat.add_zero and the hypotheses."
        });
        validate_evidence(&point, "/points/0").unwrap();
        for (field, value) in [
            ("target", "https://doi.org/10.1216/RMJ-1985-15-2-353"),
            ("target", "https://github.com/owner/repo/blob/dev/P.lean#L4"),
            ("leanDeclaration", "Nat..add_zero"),
            ("searchEvidence", " "),
        ] {
            let mut bad = point.clone();
            bad["evidence"][field] = json!(value);
            let (_, Json(error)) = validate_evidence(&bad, "/points/0").unwrap_err();
            assert_eq!(error["path"], format!("/points/0/evidence/{field}"));
        }
    }

    #[test]
    fn deep_dependencies_do_not_require_recursion_or_duplicate_the_closure() {
        let mut items: Vec<_> = (0..2000)
            .map(|i| json!({"key":i.to_string(), "derive":[(i+1).to_string()]}))
            .collect();
        let pending = analyze(&items).unwrap();
        assert_eq!(pending["pending"].as_array().unwrap().len(), 2000);
        assert_eq!(pending["byKey"]["0"]["derive"], json!(["1"]));
        items[1999]["derive"] = json!([]);
        assert_eq!(analyze(&items).unwrap()["pending"], json!([]));
    }
}
