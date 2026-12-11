use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineageNode {
    pub id: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineageEdge {
    pub source: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub relation_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineageGraph {
    pub nodes: Vec<LineageNode>,
    pub edges: Vec<LineageEdge>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Both,
    Upstream,
    Downstream,
}

impl Scope {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "upstream" => Self::Upstream,
            "downstream" => Self::Downstream,
            _ => Self::Both,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepRow {
    pub schema_name: String,
    pub object_name: String,
    pub object_type: String,
    pub table_comment: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteTarget {
    pub schema_name: String,
    pub table_name: String,
}

pub const NODE_CENTER: &str = "center";
pub const NODE_TABLE: &str = "table";
pub const NODE_VIEW: &str = "view";
pub const NODE_PROC: &str = "proc";

pub const REL_READS: &str = "reads";
pub const REL_WRITES: &str = "writes";
pub const REL_VIEW_DEPENDS: &str = "view_depends";

pub const OBJ_TABLE: &str = "TABLE";
pub const OBJ_VIEW: &str = "VIEW";
pub const OBJ_PROCEDURE: &str = "PROCEDURE";

pub fn qualify_name(schema: &str, name: &str) -> String {
    format!("{schema}.{name}")
}

pub fn proc_node_id(schema: &str, name: &str) -> String {
    format!("PROC:{}", qualify_name(schema, name))
}

pub fn edge_key(source: &str, target: &str, relation: &str) -> String {
    format!("{source}->{target}|{relation}")
}

pub fn normalize_ident(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("identifier is empty".into());
    }
    if trimmed.len() > 128 {
        return Err("identifier is too long".into());
    }
    if !trimmed.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '#' | '$')) {
        return Err(format!("invalid identifier: {trimmed}"));
    }
    Ok(trimmed.to_ascii_uppercase())
}

pub fn sql_string_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
