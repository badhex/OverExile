//! Convert GGG's classic group/orbit geometry into the same spatial graph
//! used for projection. Cluster-jewel proxies describe sockets for runtime
//! expansions and do not occupy real passive positions on the base tree.
use super::*;
use serde_json::Value;

fn orbit_degrees(count: u64, index: u64) -> Result<f64> {
    ensure!(index < count, "Invalid PoE1 passive orbit index");
    let quadrant = |per_quarter: u64, angles: &[f64]| {
        90. * (index / per_quarter) as f64 + angles[(index % per_quarter) as usize]
    };
    Ok(match count {
        16 => quadrant(4, &[0., 30., 45., 60.]),
        40 => quadrant(10, &[0., 10., 20., 30., 40., 45., 50., 60., 70., 80.]),
        _ => index as f64 * 360. / count as f64,
    })
}

pub(super) fn parse(input: &str) -> Result<ExportGraph> {
    ensure!(
        input.len() <= MAX_TREE_BYTES,
        "Passive tree export is too large"
    );
    let mut raw: Value = serde_json::from_str(input).context("Invalid PoE1 passive tree export")?;
    let groups = raw["groups"].take();
    let constants = raw["constants"].take();
    let nodes = raw["nodes"]
        .as_object_mut()
        .context("Missing PoE1 passives")?;
    ensure!(nodes.len() <= MAX_TREE_NODES, "Invalid passive node count");
    nodes.retain(|id, node| {
        id != "root"
            && node["group"].is_u64()
            && node["isProxy"] != true
            && groups[node["group"].to_string()]["isProxy"] != true
    });
    let placed: BTreeSet<_> = nodes.keys().cloned().collect();
    for (id, node) in nodes {
        let group = &groups[node["group"].to_string()];
        let orbit = node["orbit"]
            .as_u64()
            .context("Missing PoE1 passive orbit")? as usize;
        let count = constants["skillsPerOrbit"][orbit]
            .as_u64()
            .context("Missing PoE1 orbit size")?;
        let index = node["orbitIndex"]
            .as_u64()
            .context("Missing PoE1 orbit index")?;
        let angle = orbit_degrees(count, index)?.to_radians();
        let radius = constants["orbitRadii"][orbit]
            .as_f64()
            .context("Missing PoE1 orbit radius")?;
        node["x"] =
            json!(group["x"].as_f64().context("Missing PoE1 group x")? + radius * angle.sin());
        node["y"] =
            json!(group["y"].as_f64().context("Missing PoE1 group y")? - radius * angle.cos());
        node["id"] = json!(id);
        if let Some(index) = node["classStartIndex"].as_u64() {
            node["classStartIndex"] = json!([index]);
        }
        if let Some(ascendancy) = node.get_mut("ascendancyName").map(Value::take) {
            node["ascendancyId"] = ascendancy;
        }
        for field in ["in", "out"] {
            if let Some(links) = node.get_mut(field).and_then(Value::as_array_mut) {
                links.retain(|link| {
                    link.as_str().is_some_and(|id| placed.contains(id))
                        || link
                            .as_u64()
                            .is_some_and(|id| placed.contains(&id.to_string()))
                });
            }
        }
    }
    raw["groups"] = groups;
    serde_json::from_value(raw).context("Invalid PoE1 graph metadata")
}
