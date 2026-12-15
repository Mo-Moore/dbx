use serde::{Deserialize, Serialize};

/// Dialects covered by DataAssets TypeMapping keys (plus Dameng as Oracle emit variant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Dialect {
    Mysql,
    Oracle,
    Postgresql,
    Sqlserver,
    Db2,
    Argodb,
    /// Uses Oracle mapping pair + Oracle emitter with CHAR length (DM-style).
    Dm,
}

impl Dialect {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "MYSQL" | "MARIADB" => Ok(Self::Mysql),
            "ORACLE" | "OCEANBASE_ORACLE" | "OCEANBASE-ORACLE" => Ok(Self::Oracle),
            "POSTGRESQL" | "POSTGRES" | "PG" | "KINGBASE" => Ok(Self::Postgresql),
            "SQLSERVER" | "MSSQL" => Ok(Self::Sqlserver),
            "DB2" => Ok(Self::Db2),
            "ARGODB" | "ARGO" | "HIVE" => Ok(Self::Argodb),
            "DM" | "DAMENG" => Ok(Self::Dm),
            other => Err(format!("unsupported dialect: {other}")),
        }
    }

    /// Key fragment used in TypeMapping pair names (`MYSQL`, `ORACLE`, …).
    pub fn mapping_key(self) -> &'static str {
        match self {
            Self::Mysql => "MYSQL",
            Self::Oracle | Self::Dm => "ORACLE",
            Self::Postgresql => "POSTGRESQL",
            Self::Sqlserver => "SQLSERVER",
            Self::Db2 => "DB2",
            Self::Argodb => "ARGODB",
        }
    }

    pub fn type_scala_key(self) -> &'static str {
        match self {
            Self::Mysql => "MYSQL_TYPE_SCALA",
            Self::Oracle | Self::Dm => "ORACLE_TYPE_SCALA",
            Self::Postgresql => "POSTGRESQL_TYPE_SCALA",
            Self::Sqlserver => "SQLSERVER_TYPE_SCALA",
            Self::Db2 => "DB2_TYPE_SCALA",
            Self::Argodb => "ARGODB_TYPE_SCALA",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Mysql => "MYSQL",
            Self::Oracle => "ORACLE",
            Self::Postgresql => "POSTGRESQL",
            Self::Sqlserver => "SQLSERVER",
            Self::Db2 => "DB2",
            Self::Argodb => "ARGODB",
            Self::Dm => "DM",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Mysql => "MySQL",
            Self::Oracle => "Oracle",
            Self::Postgresql => "PostgreSQL",
            Self::Sqlserver => "SQL Server",
            Self::Db2 => "DB2",
            Self::Argodb => "ArgoDB",
            Self::Dm => "Dameng",
        }
    }

    pub fn all_ui() -> &'static [Dialect] {
        &[
            Self::Mysql,
            Self::Oracle,
            Self::Dm,
            Self::Postgresql,
            Self::Sqlserver,
            Self::Db2,
            Self::Argodb,
        ]
    }

    pub fn pair_key(source: Dialect, target: Dialect) -> String {
        format!("{}2{}", source.mapping_key(), target.mapping_key())
    }

    pub fn is_oracle_family(self) -> bool {
        matches!(self, Self::Oracle | Self::Dm)
    }

    pub fn fallback_text_type(self) -> &'static str {
        match self {
            Self::Oracle | Self::Dm | Self::Db2 => "CLOB",
            Self::Sqlserver => "NVARCHAR(MAX)",
            Self::Mysql => "TEXT",
            Self::Postgresql | Self::Argodb => "TEXT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LengthPolicy {
    /// CHAR main path: character length 1:1 with Oracle-family `(n CHAR)`.
    /// Template markers still overlay DataAssets coefficient scaling.
    Char,
    /// Deprecated alias accepted for API compatibility; treated as [`LengthPolicy::Char`].
    ByteCoefficient,
}

impl LengthPolicy {
    pub fn parse(raw: &str) -> Self {
        // byte-coefficient is no longer a separate user strategy; keep parsing for old clients.
        let _ = raw;
        Self::Char
    }
}

impl Default for LengthPolicy {
    fn default() -> Self {
        Self::Char
    }
}
