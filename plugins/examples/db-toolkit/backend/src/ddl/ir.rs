use serde::{Deserialize, Serialize};

use super::dialect::{Dialect, LengthPolicy};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnIR {
    pub name: String,
    /// Raw source type spelling, e.g. `varchar(100)`, `NUMBER`, `timestamp without time zone`.
    pub data_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_maximum_length: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric_precision: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric_scale: Option<i32>,
    #[serde(default)]
    pub nullable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default)]
    pub primary_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableIR {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub columns: Vec<ColumnIR>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertWarning {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertOptions {
    pub source_dialect: Dialect,
    pub target_dialect: Dialect,
    /// Kept for API compatibility; conversion always uses the CHAR main path.
    /// Template markers (`编码系数` / `系数转换`) drive optional scaling.
    #[serde(default)]
    pub length_policy: LengthPolicy,
    /// Target charset for DataAssets `编码系数` templates (e.g. `utf8`, `gbk`).
    #[serde(default = "default_charset")]
    pub target_charset: String,
    /// Source charset for DataAssets `系数转换` templates; defaults to target when omitted.
    #[serde(default = "default_charset")]
    pub source_charset: String,
    #[serde(default = "default_true")]
    pub include_comments: bool,
    #[serde(default = "default_true")]
    pub quote_identifiers: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_schema: Option<String>,
}

fn default_charset() -> String {
    "utf8".into()
}

fn default_true() -> bool {
    true
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            source_dialect: Dialect::Mysql,
            target_dialect: Dialect::Oracle,
            length_policy: LengthPolicy::Char,
            target_charset: default_charset(),
            source_charset: default_charset(),
            include_comments: true,
            quote_identifiers: true,
            target_schema: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TargetColumnSpec {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub comment: Option<String>,
    pub primary_key: bool,
}

#[derive(Debug, Clone)]
pub struct TargetTableSpec {
    pub name: String,
    pub schema: Option<String>,
    pub comment: Option<String>,
    pub columns: Vec<TargetColumnSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertedTableSql {
    pub source_table: String,
    pub target_table: String,
    pub statements: Vec<String>,
    pub warnings: Vec<ConvertWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertResult {
    pub tables: Vec<ConvertedTableSql>,
    /// Target-dialect DDL (mapped types).
    pub sql: String,
    /// Source-dialect DDL (original types, no TypeMapping).
    #[serde(default)]
    pub source_sql: String,
    pub warnings: Vec<ConvertWarning>,
}
