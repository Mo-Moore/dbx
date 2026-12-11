use std::collections::{HashMap, HashSet, VecDeque};

use super::oracle_sql::{
    derive_write_target, downstream_consumers_sql, object_type_sql, parse_dep_rows, procedure_exists_sql,
    upstream_tables_sql, view_deps_sql,
};
use super::types::{
    edge_key, normalize_ident, proc_node_id, qualify_name, DepRow, LineageEdge, LineageGraph, LineageNode, Scope,
    WriteTarget, NODE_CENTER, NODE_PROC, NODE_TABLE, NODE_VIEW, OBJ_PROCEDURE, OBJ_TABLE, OBJ_VIEW, REL_READS,
    REL_VIEW_DEPENDS, REL_WRITES,
};

pub trait QueryExecutor {
    fn query_rows(&mut self, sql: &str) -> Result<(Vec<String>, Vec<Vec<String>>), String>;
}

#[derive(Clone)]
enum UpstreamItem {
    Proc { owner: String, name: String, sink_id: String },
    View { owner: String, name: String, sink_id: String },
}

#[derive(Clone)]
struct DownstreamItem {
    owner: String,
    name: String,
    node_id: String,
}

pub struct LineageRequest {
    pub owner: String,
    pub name: String,
    pub object_type: String,
    pub level: u32,
    pub scope: Scope,
}

pub fn build_lineage_graph(executor: &mut dyn QueryExecutor, request: LineageRequest) -> Result<LineageGraph, String> {
    let owner = normalize_ident(&request.owner)?;
    let name = normalize_ident(&request.name)?;
    let object_type = request.object_type.trim().to_ascii_uppercase();
    let level = request.level.clamp(1, 10);
    let mut warnings = Vec::new();
    let mut truncated = false;

    let mut node_map: HashMap<String, LineageNode> = HashMap::new();
    let mut edge_map: HashMap<String, LineageEdge> = HashMap::new();
    let mut visited_objects: HashSet<String> = HashSet::new();
    let mut visited_upstream: HashSet<String> = HashSet::new();
    let mut visited_downstream: HashSet<String> = HashSet::new();

    let mut upstream_frontier: Vec<UpstreamItem> = Vec::new();
    let mut downstream_frontier: Vec<DownstreamItem> = Vec::new();

    let center_id = if object_type == OBJ_PROCEDURE {
        let id = proc_node_id(&owner, &name);
        put_node(
            &mut node_map,
            &mut visited_objects,
            LineageNode {
                id: id.clone(),
                node_type: NODE_CENTER.into(),
                label: qualify_name(&owner, &name),
                schema_name: Some(owner.clone()),
                table_name: Some(name.clone()),
                table_comment: None,
                level: Some(0),
            },
        );
        visited_upstream.insert(format!("PROC:{}", qualify_name(&owner, &name)));
        visited_downstream.insert(format!("DOWN:PROC:{}", qualify_name(&owner, &name)));

        // L1 writes (SP_ convention)
        for target in resolve_write_targets(&owner, &name) {
            let target_id = qualify_name(&target.schema_name, &target.table_name);
            put_node(
                &mut node_map,
                &mut visited_objects,
                LineageNode {
                    id: target_id.clone(),
                    node_type: NODE_TABLE.into(),
                    label: target_id.clone(),
                    schema_name: Some(target.schema_name.clone()),
                    table_name: Some(target.table_name.clone()),
                    table_comment: None,
                    level: Some(-1),
                },
            );
            put_edge(&mut edge_map, &id, &target_id, REL_WRITES);
            downstream_frontier.push(DownstreamItem {
                owner: target.schema_name,
                name: target.table_name,
                node_id: target_id,
            });
        }

        // L1 reads
        match query_deps(executor, &upstream_tables_sql(&owner, &name), &mut warnings, &mut truncated) {
            Ok(deps) => {
                let covered = tables_covered_by_views(executor, &deps, &mut warnings);
                for dep in deps {
                    let dep_schema = if dep.schema_name.is_empty() { owner.clone() } else { dep.schema_name };
                    let dep_id = qualify_name(&dep_schema, &dep.object_name);
                    if covered.contains(&dep_id) && dep.object_type == OBJ_TABLE {
                        continue;
                    }
                    let node_type = if dep.object_type == OBJ_VIEW { NODE_VIEW } else { NODE_TABLE };
                    put_node(
                        &mut node_map,
                        &mut visited_objects,
                        LineageNode {
                            id: dep_id.clone(),
                            node_type: node_type.into(),
                            label: dep_id.clone(),
                            schema_name: Some(dep_schema.clone()),
                            table_name: Some(dep.object_name.clone()),
                            table_comment: non_empty(dep.table_comment),
                            level: Some(1),
                        },
                    );
                    put_edge(&mut edge_map, &dep_id, &id, REL_READS);
                    enqueue_upstream(
                        executor,
                        &mut upstream_frontier,
                        &mut visited_upstream,
                        &dep_schema,
                        &dep.object_name,
                        &dep.object_type,
                        &dep_id,
                        &mut warnings,
                    );
                }
            }
            Err(error) => warnings.push(format!("upstream query failed: {error}")),
        }
        id
    } else {
        // TABLE / VIEW center
        let resolved_type = if object_type == OBJ_VIEW || object_type == OBJ_TABLE {
            object_type.clone()
        } else {
            resolve_object_type(executor, &owner, &name, &mut warnings).unwrap_or_else(|| OBJ_TABLE.into())
        };
        let id = qualify_name(&owner, &name);
        put_node(
            &mut node_map,
            &mut visited_objects,
            LineageNode {
                id: id.clone(),
                node_type: NODE_CENTER.into(),
                label: id.clone(),
                schema_name: Some(owner.clone()),
                table_name: Some(name.clone()),
                table_comment: None,
                level: Some(0),
            },
        );

        if resolved_type == OBJ_VIEW {
            if let Ok(deps) = query_deps(executor, &view_deps_sql(&owner, &name), &mut warnings, &mut truncated) {
                for dep in deps {
                    let dep_schema = if dep.schema_name.is_empty() { owner.clone() } else { dep.schema_name };
                    let dep_id = qualify_name(&dep_schema, &dep.object_name);
                    let dep_type = if dep.object_type == OBJ_VIEW { NODE_VIEW } else { NODE_TABLE };
                    put_node(
                        &mut node_map,
                        &mut visited_objects,
                        LineageNode {
                            id: dep_id.clone(),
                            node_type: dep_type.into(),
                            label: dep_id.clone(),
                            schema_name: Some(dep_schema.clone()),
                            table_name: Some(dep.object_name.clone()),
                            table_comment: non_empty(dep.table_comment),
                            level: Some(1),
                        },
                    );
                    put_edge(&mut edge_map, &dep_id, &id, REL_VIEW_DEPENDS);
                    enqueue_upstream(
                        executor,
                        &mut upstream_frontier,
                        &mut visited_upstream,
                        &dep_schema,
                        &dep.object_name,
                        &dep.object_type,
                        &dep_id,
                        &mut warnings,
                    );
                }
            }
        } else {
            enqueue_upstream(
                executor,
                &mut upstream_frontier,
                &mut visited_upstream,
                &owner,
                &name,
                &resolved_type,
                &id,
                &mut warnings,
            );
        }

        downstream_frontier.push(DownstreamItem { owner: owner.clone(), name: name.clone(), node_id: id.clone() });
        id
    };

    let expand_rounds = level.saturating_sub(1) as usize;
    if expand_rounds > 0 && matches!(request.scope, Scope::Both | Scope::Upstream) {
        expand_upstream(
            executor,
            &mut node_map,
            &mut edge_map,
            &mut visited_objects,
            &mut visited_upstream,
            &mut upstream_frontier,
            expand_rounds,
            &mut warnings,
            &mut truncated,
        );
    }
    if expand_rounds > 0 && matches!(request.scope, Scope::Both | Scope::Downstream) {
        expand_downstream(
            executor,
            &mut node_map,
            &mut edge_map,
            &mut visited_objects,
            &mut visited_downstream,
            &mut downstream_frontier,
            expand_rounds,
            &center_id,
            &mut warnings,
            &mut truncated,
        );
    }

    prune_direct_edges_covered_by_view_paths(&mut edge_map);
    prune_write_read_self_loops(&mut edge_map);
    recalculate_levels(&mut node_map, &edge_map, &center_id);
    apply_scope(&mut node_map, &mut edge_map, request.scope, &center_id);

    let mut nodes: Vec<_> = node_map.into_values().collect();
    nodes.sort_by(|a, b| a.id.cmp(&b.id));
    let mut edges: Vec<_> = edge_map.into_values().collect();
    edges.sort_by(|a, b| (&a.source, &a.target, &a.relation_type).cmp(&(&b.source, &b.target, &b.relation_type)));

    Ok(LineageGraph { nodes, edges, truncated, warnings })
}

fn expand_upstream(
    executor: &mut dyn QueryExecutor,
    node_map: &mut HashMap<String, LineageNode>,
    edge_map: &mut HashMap<String, LineageEdge>,
    visited_objects: &mut HashSet<String>,
    visited_upstream: &mut HashSet<String>,
    frontier: &mut Vec<UpstreamItem>,
    rounds: usize,
    warnings: &mut Vec<String>,
    truncated: &mut bool,
) {
    let mut current = std::mem::take(frontier);
    for _ in 0..rounds {
        if current.is_empty() {
            break;
        }
        let level_base = node_map.values().filter_map(|n| n.level).max().unwrap_or(0);
        let write_level = level_base + 1;
        let mut next = Vec::new();
        for item in current {
            match item {
                UpstreamItem::Proc { owner, name, sink_id } => {
                    let proc_id = proc_node_id(&owner, &name);
                    ensure_proc_node(node_map, visited_objects, &proc_id, &owner, &name, write_level);
                    let writes = resolve_write_targets(&owner, &name);
                    if writes.is_empty() {
                        if sink_id != proc_id {
                            put_edge(edge_map, &proc_id, &sink_id, REL_WRITES);
                        }
                    } else {
                        for target in writes {
                            let target_id = qualify_name(&target.schema_name, &target.table_name);
                            put_node(
                                node_map,
                                visited_objects,
                                LineageNode {
                                    id: target_id.clone(),
                                    node_type: NODE_TABLE.into(),
                                    label: target_id.clone(),
                                    schema_name: Some(target.schema_name),
                                    table_name: Some(target.table_name),
                                    table_comment: None,
                                    level: Some(write_level),
                                },
                            );
                            put_edge(edge_map, &proc_id, &target_id, REL_WRITES);
                        }
                    }
                    if let Ok(deps) = query_deps(executor, &upstream_tables_sql(&owner, &name), warnings, truncated) {
                        let covered = tables_covered_by_views(executor, &deps, warnings);
                        for dep in deps {
                            let dep_schema = if dep.schema_name.is_empty() { owner.clone() } else { dep.schema_name };
                            let dep_id = qualify_name(&dep_schema, &dep.object_name);
                            if covered.contains(&dep_id) && dep.object_type == OBJ_TABLE {
                                continue;
                            }
                            let node_type = if dep.object_type == OBJ_VIEW { NODE_VIEW } else { NODE_TABLE };
                            put_node(
                                node_map,
                                visited_objects,
                                LineageNode {
                                    id: dep_id.clone(),
                                    node_type: node_type.into(),
                                    label: dep_id.clone(),
                                    schema_name: Some(dep_schema.clone()),
                                    table_name: Some(dep.object_name.clone()),
                                    table_comment: non_empty(dep.table_comment),
                                    level: Some(write_level),
                                },
                            );
                            put_edge(edge_map, &dep_id, &proc_id, REL_READS);
                            enqueue_upstream(
                                executor,
                                &mut next,
                                visited_upstream,
                                &dep_schema,
                                &dep.object_name,
                                &dep.object_type,
                                &dep_id,
                                warnings,
                            );
                        }
                    }
                }
                UpstreamItem::View { owner, name, sink_id } => {
                    if let Ok(deps) = query_deps(executor, &view_deps_sql(&owner, &name), warnings, truncated) {
                        for dep in deps {
                            let dep_schema = if dep.schema_name.is_empty() { owner.clone() } else { dep.schema_name };
                            let dep_id = qualify_name(&dep_schema, &dep.object_name);
                            let node_type = if dep.object_type == OBJ_VIEW { NODE_VIEW } else { NODE_TABLE };
                            put_node(
                                node_map,
                                visited_objects,
                                LineageNode {
                                    id: dep_id.clone(),
                                    node_type: node_type.into(),
                                    label: dep_id.clone(),
                                    schema_name: Some(dep_schema.clone()),
                                    table_name: Some(dep.object_name.clone()),
                                    table_comment: non_empty(dep.table_comment),
                                    level: Some(write_level),
                                },
                            );
                            put_edge(edge_map, &dep_id, &sink_id, REL_VIEW_DEPENDS);
                            enqueue_upstream(
                                executor,
                                &mut next,
                                visited_upstream,
                                &dep_schema,
                                &dep.object_name,
                                &dep.object_type,
                                &dep_id,
                                warnings,
                            );
                        }
                    }
                }
            }
        }
        current = next;
    }
}

fn expand_downstream(
    executor: &mut dyn QueryExecutor,
    node_map: &mut HashMap<String, LineageNode>,
    edge_map: &mut HashMap<String, LineageEdge>,
    visited_objects: &mut HashSet<String>,
    visited_downstream: &mut HashSet<String>,
    frontier: &mut Vec<DownstreamItem>,
    rounds: usize,
    center_id: &str,
    warnings: &mut Vec<String>,
    truncated: &mut bool,
) {
    let mut current = std::mem::take(frontier);
    for _ in 0..rounds {
        if current.is_empty() {
            break;
        }
        let level_base = node_map.values().filter_map(|n| n.level).min().unwrap_or(0);
        let next_level = level_base - 1;
        let mut next = Vec::new();
        for item in current {
            let Ok(consumers) =
                query_deps(executor, &downstream_consumers_sql(&item.owner, &item.name), warnings, truncated)
            else {
                continue;
            };
            for consumer in consumers {
                let consumer_schema =
                    if consumer.schema_name.is_empty() { item.owner.clone() } else { consumer.schema_name };
                let consumer_name = consumer.object_name;
                if consumer_name.is_empty() {
                    continue;
                }
                if consumer.object_type == OBJ_PROCEDURE {
                    let proc_id = proc_node_id(&consumer_schema, &consumer_name);
                    if proc_id == center_id || has_writes_edge(edge_map, &proc_id, &item.node_id) {
                        continue;
                    }
                    let expand_key = format!("DOWN:PROC:{}", qualify_name(&consumer_schema, &consumer_name));
                    if !visited_downstream.insert(expand_key) {
                        continue;
                    }
                    ensure_proc_node(node_map, visited_objects, &proc_id, &consumer_schema, &consumer_name, next_level);
                    put_edge(edge_map, &item.node_id, &proc_id, REL_READS);
                    for target in resolve_write_targets(&consumer_schema, &consumer_name) {
                        let target_id = qualify_name(&target.schema_name, &target.table_name);
                        put_node(
                            node_map,
                            visited_objects,
                            LineageNode {
                                id: target_id.clone(),
                                node_type: NODE_TABLE.into(),
                                label: target_id.clone(),
                                schema_name: Some(target.schema_name.clone()),
                                table_name: Some(target.table_name.clone()),
                                table_comment: None,
                                level: Some(next_level - 1),
                            },
                        );
                        put_edge(edge_map, &proc_id, &target_id, REL_WRITES);
                        next.push(DownstreamItem {
                            owner: target.schema_name,
                            name: target.table_name,
                            node_id: target_id,
                        });
                    }
                } else if consumer.object_type == OBJ_VIEW {
                    let view_id = qualify_name(&consumer_schema, &consumer_name);
                    let expand_key = format!("DOWN:VIEW:{view_id}");
                    if !visited_downstream.insert(expand_key) {
                        continue;
                    }
                    put_node(
                        node_map,
                        visited_objects,
                        LineageNode {
                            id: view_id.clone(),
                            node_type: NODE_VIEW.into(),
                            label: view_id.clone(),
                            schema_name: Some(consumer_schema.clone()),
                            table_name: Some(consumer_name.clone()),
                            table_comment: non_empty(consumer.table_comment),
                            level: Some(next_level),
                        },
                    );
                    put_edge(edge_map, &item.node_id, &view_id, REL_VIEW_DEPENDS);
                    next.push(DownstreamItem { owner: consumer_schema, name: consumer_name, node_id: view_id });
                }
            }
        }
        current = next;
    }
}

fn enqueue_upstream(
    executor: &mut dyn QueryExecutor,
    frontier: &mut Vec<UpstreamItem>,
    visited: &mut HashSet<String>,
    schema: &str,
    name: &str,
    object_type: &str,
    sink_id: &str,
    warnings: &mut Vec<String>,
) {
    if object_type == OBJ_VIEW {
        let key = format!("VIEW:{}", qualify_name(schema, name));
        if visited.insert(key) {
            frontier.push(UpstreamItem::View {
                owner: schema.into(),
                name: name.into(),
                sink_id: sink_id.into(),
            });
        }
        return;
    }
    let producer = format!("SP_{name}");
    let key = format!("PROC:{}", qualify_name(schema, &producer));
    if !visited.insert(key.clone()) {
        return;
    }
    match procedure_exists(executor, schema, &producer, warnings) {
        Ok(true) => frontier.push(UpstreamItem::Proc {
            owner: schema.into(),
            name: producer,
            sink_id: sink_id.into(),
        }),
        Ok(false) => {
            visited.remove(&key);
        }
        Err(_) => {
            visited.remove(&key);
        }
    }
}

fn resolve_write_targets(owner: &str, procedure_name: &str) -> Vec<WriteTarget> {
    let mut out = Vec::new();
    if let Some(mut target) = derive_write_target(procedure_name) {
        if target.schema_name.is_empty() {
            target.schema_name = owner.to_string();
        }
        out.push(target);
    }
    out
}

fn tables_covered_by_views(
    executor: &mut dyn QueryExecutor,
    deps: &[DepRow],
    warnings: &mut Vec<String>,
) -> HashSet<String> {
    let mut covered = HashSet::new();
    let mut truncated = false;
    for dep in deps {
        if dep.object_type != OBJ_VIEW {
            continue;
        }
        let schema = if dep.schema_name.is_empty() { continue } else { &dep.schema_name };
        if let Ok(view_deps) = query_deps(executor, &view_deps_sql(schema, &dep.object_name), warnings, &mut truncated) {
            for nested in view_deps {
                if nested.object_type == OBJ_TABLE {
                    let nested_schema = if nested.schema_name.is_empty() {
                        schema.clone()
                    } else {
                        nested.schema_name
                    };
                    covered.insert(qualify_name(&nested_schema, &nested.object_name));
                }
            }
        }
    }
    covered
}

fn query_deps(
    executor: &mut dyn QueryExecutor,
    sql: &str,
    warnings: &mut Vec<String>,
    truncated: &mut bool,
) -> Result<Vec<DepRow>, String> {
    let (columns, rows) = executor.query_rows(sql)?;
    if rows.len() >= 1000 {
        *truncated = true;
        warnings.push("dependency query hit MCP max_rows (1000); graph may be incomplete".into());
    }
    Ok(parse_dep_rows(&columns, &rows))
}

fn procedure_exists(
    executor: &mut dyn QueryExecutor,
    owner: &str,
    name: &str,
    warnings: &mut Vec<String>,
) -> Result<bool, String> {
    match executor.query_rows(&procedure_exists_sql(owner, name)) {
        Ok((columns, rows)) => {
            let idx = columns.iter().position(|c| c.eq_ignore_ascii_case("cnt") || c.eq_ignore_ascii_case("COUNT(1)"));
            let value = idx.and_then(|i| rows.first()?.get(i)).map(|s| s.trim()).unwrap_or("0");
            Ok(value.parse::<i64>().unwrap_or(0) > 0)
        }
        Err(error) => {
            warnings.push(format!("procedureExists failed for {owner}.{name}: {error}"));
            Err(error)
        }
    }
}

fn resolve_object_type(
    executor: &mut dyn QueryExecutor,
    owner: &str,
    name: &str,
    warnings: &mut Vec<String>,
) -> Option<String> {
    match executor.query_rows(&object_type_sql(owner, name)) {
        Ok((columns, rows)) => {
            let idx = columns.iter().position(|c| c.eq_ignore_ascii_case("object_type"));
            rows.first().and_then(|row| idx.and_then(|i| row.get(i))).map(|v| v.trim().to_ascii_uppercase())
        }
        Err(error) => {
            warnings.push(format!("object type lookup failed: {error}"));
            None
        }
    }
}

fn put_node(map: &mut HashMap<String, LineageNode>, visited: &mut HashSet<String>, node: LineageNode) {
    if visited.insert(node.id.clone()) {
        map.insert(node.id.clone(), node);
    }
}

fn put_edge(map: &mut HashMap<String, LineageEdge>, source: &str, target: &str, relation: &str) {
    let key = edge_key(source, target, relation);
    map.entry(key).or_insert_with(|| LineageEdge {
        source: source.into(),
        target: target.into(),
        label: Some(relation.into()),
        relation_type: relation.into(),
    });
}

fn ensure_proc_node(
    map: &mut HashMap<String, LineageNode>,
    visited: &mut HashSet<String>,
    id: &str,
    owner: &str,
    name: &str,
    level: i32,
) {
    put_node(
        map,
        visited,
        LineageNode {
            id: id.into(),
            node_type: NODE_PROC.into(),
            label: qualify_name(owner, name),
            schema_name: Some(owner.into()),
            table_name: Some(name.into()),
            table_comment: None,
            level: Some(level),
        },
    );
}

fn has_writes_edge(edge_map: &HashMap<String, LineageEdge>, proc_id: &str, table_id: &str) -> bool {
    edge_map.contains_key(&edge_key(proc_id, table_id, REL_WRITES))
}

fn prune_write_read_self_loops(edge_map: &mut HashMap<String, LineageEdge>) {
    let write_pairs: HashSet<String> = edge_map
        .values()
        .filter(|e| e.relation_type == REL_WRITES)
        .map(|e| format!("{}->{}", e.source, e.target))
        .collect();
    edge_map.retain(|_, edge| {
        if edge.relation_type != REL_READS {
            return true;
        }
        !write_pairs.contains(&format!("{}->{}", edge.target, edge.source))
    });
}

fn prune_direct_edges_covered_by_view_paths(edge_map: &mut HashMap<String, LineageEdge>) {
    let edges: Vec<_> = edge_map.values().cloned().collect();
    let mut direct_pairs = HashSet::new();
    for view_edge in &edges {
        if view_edge.relation_type != REL_VIEW_DEPENDS {
            continue;
        }
        for via in &edges {
            if via.relation_type != REL_READS {
                continue;
            }
            if via.source == view_edge.target {
                direct_pairs.insert(format!("{}->{}", view_edge.source, via.target));
            }
        }
    }
    edge_map.retain(|_, edge| {
        if edge.relation_type != REL_READS {
            return true;
        }
        !direct_pairs.contains(&format!("{}->{}", edge.source, edge.target))
    });
}

fn recalculate_levels(node_map: &mut HashMap<String, LineageNode>, edge_map: &HashMap<String, LineageEdge>, center_id: &str) {
    let mut table_upstream: HashMap<String, Vec<String>> = HashMap::new();
    let mut writes_of_proc: HashMap<String, Vec<String>> = HashMap::new();

    for edge in edge_map.values() {
        if edge.relation_type == REL_WRITES {
            writes_of_proc.entry(edge.source.clone()).or_default().push(edge.target.clone());
        } else if edge.relation_type == REL_READS || edge.relation_type == REL_VIEW_DEPENDS {
            table_upstream.entry(edge.target.clone()).or_default().push(edge.source.clone());
        }
    }
    for edge in edge_map.values() {
        if edge.relation_type != REL_READS {
            continue;
        }
        let proc_id = &edge.target;
        let upstream_table = &edge.source;
        for written in writes_of_proc.get(proc_id).into_iter().flatten() {
            table_upstream.entry(written.clone()).or_default().push(upstream_table.clone());
        }
        if node_map.get(proc_id).map(|n| n.node_type == NODE_CENTER).unwrap_or(false) {
            table_upstream.entry(proc_id.clone()).or_default().push(upstream_table.clone());
        }
    }

    for node in node_map.values_mut() {
        node.level = None;
    }
    if let Some(center) = node_map.get_mut(center_id) {
        center.level = Some(0);
    } else {
        return;
    }

    let mut queue = VecDeque::new();
    let mut visited = HashSet::new();
    queue.push_back(center_id.to_string());
    visited.insert(center_id.to_string());
    while let Some(current_id) = queue.pop_front() {
        let current_level = node_map.get(&current_id).and_then(|n| n.level).unwrap_or(0);
        let current_type = node_map.get(&current_id).map(|n| n.node_type.clone()).unwrap_or_default();
        if current_type == NODE_PROC {
            continue;
        }
        for upstream_id in table_upstream.get(&current_id).into_iter().flatten() {
            let Some(upstream) = node_map.get(upstream_id) else { continue };
            if upstream.node_type == NODE_PROC {
                continue;
            }
            if !visited.insert(upstream_id.clone()) {
                continue;
            }
            if let Some(node) = node_map.get_mut(upstream_id) {
                node.level = Some(current_level + 1);
            }
            queue.push_back(upstream_id.clone());
        }
    }

    let mut down_queue = VecDeque::new();
    let mut down_visited = HashSet::new();
    for written in writes_of_proc.get(center_id).into_iter().flatten() {
        if let Some(node) = node_map.get_mut(written) {
            if node.node_type == NODE_PROC {
                continue;
            }
            if down_visited.insert(written.clone()) {
                node.level = Some(-1);
                down_queue.push_back(written.clone());
            }
        }
    }
    // Build reverse downstream adjacency from view_depends / reads→writes chain
    let mut table_downstream: HashMap<String, Vec<String>> = HashMap::new();
    for (target, sources) in &table_upstream {
        for source in sources {
            table_downstream.entry(source.clone()).or_default().push(target.clone());
        }
    }
    while let Some(current_id) = down_queue.pop_front() {
        let current_level = node_map.get(&current_id).and_then(|n| n.level).unwrap_or(0);
        for down_id in table_downstream.get(&current_id).into_iter().flatten() {
            let Some(down) = node_map.get(down_id) else { continue };
            if down.node_type == NODE_PROC || down_id == center_id {
                continue;
            }
            if !down_visited.insert(down_id.clone()) {
                continue;
            }
            if let Some(node) = node_map.get_mut(down_id) {
                node.level = Some(current_level - 1);
            }
            down_queue.push_back(down_id.clone());
        }
    }

    // Assign proc levels from neighboring tables
    for edge in edge_map.values() {
        if edge.relation_type == REL_WRITES {
            let table_level = node_map.get(&edge.target).and_then(|n| n.level);
            if let (Some(level), Some(proc)) = (table_level, node_map.get_mut(&edge.source)) {
                if proc.node_type == NODE_PROC && proc.level.is_none() {
                    proc.level = Some(level + 1);
                }
            }
        } else if edge.relation_type == REL_READS {
            let table_level = node_map.get(&edge.source).and_then(|n| n.level);
            if let (Some(level), Some(proc)) = (table_level, node_map.get_mut(&edge.target)) {
                if proc.node_type == NODE_PROC && proc.level.is_none() {
                    proc.level = Some(level);
                }
            }
        }
    }
}

fn apply_scope(
    node_map: &mut HashMap<String, LineageNode>,
    edge_map: &mut HashMap<String, LineageEdge>,
    scope: Scope,
    center_id: &str,
) {
    if scope == Scope::Both {
        return;
    }
    let keep_nodes: HashSet<String> = node_map
        .iter()
        .filter(|(id, node)| {
            if *id == center_id {
                return true;
            }
            match (scope, node.level) {
                (Scope::Upstream, Some(level)) => level >= 0,
                (Scope::Downstream, Some(level)) => level <= 0,
                (Scope::Upstream, None) | (Scope::Downstream, None) => false,
                _ => true,
            }
        })
        .map(|(id, _)| id.clone())
        .collect();
    edge_map.retain(|_, edge| keep_nodes.contains(&edge.source) && keep_nodes.contains(&edge.target));
    node_map.retain(|id, _| keep_nodes.contains(id));
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}
