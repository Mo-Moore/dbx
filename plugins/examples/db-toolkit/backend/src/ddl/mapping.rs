use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::Value;

use super::dialect::Dialect;

static TYPE_MAPPING: OnceLock<HashMap<String, HashMap<String, String>>> = OnceLock::new();
static TYPE_SCALA: OnceLock<HashMap<String, HashSet<String>>> = OnceLock::new();

const TYPE_MAPPING_JSON: &str = include_str!("../../../assets/ddl/TypeMapping.json");
const TYPE_PROPERTIES_JSON: &str = include_str!("../../../assets/ddl/TypeProperties.json");

fn load_type_mapping() -> HashMap<String, HashMap<String, String>> {
    let value: Value = serde_json::from_str(TYPE_MAPPING_JSON).expect("TypeMapping.json");
    let mut out = HashMap::new();
    let Some(object) = value.as_object() else {
        return out;
    };
    for (pair, mapping) in object {
        let mut inner = HashMap::new();
        if let Some(map) = mapping.as_object() {
            for (source_type, target_type) in map {
                if let Some(target) = target_type.as_str() {
                    inner.insert(source_type.to_ascii_uppercase(), target.to_string());
                }
            }
        }
        out.insert(pair.to_ascii_uppercase(), inner);
    }
    out
}

fn load_type_scala() -> HashMap<String, HashSet<String>> {
    let value: Value = serde_json::from_str(TYPE_PROPERTIES_JSON).expect("TypeProperties.json");
    let mut out = HashMap::new();
    let Some(type_scala) = value.get("typeScala").and_then(Value::as_object) else {
        return out;
    };
    for (key, list) in type_scala {
        let mut set = HashSet::new();
        if let Some(raw) = list.as_str() {
            for part in raw.split(',') {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    set.insert(trimmed.to_ascii_lowercase());
                }
            }
        }
        out.insert(key.to_ascii_uppercase(), set);
    }
    out
}

pub fn type_mapping() -> &'static HashMap<String, HashMap<String, String>> {
    TYPE_MAPPING.get_or_init(load_type_mapping)
}

pub fn type_scala() -> &'static HashMap<String, HashSet<String>> {
    TYPE_SCALA.get_or_init(load_type_scala)
}

pub fn pair_mapping(source: Dialect, target: Dialect) -> Option<&'static HashMap<String, String>> {
    let key = Dialect::pair_key(source, target);
    type_mapping().get(&key)
}

pub fn lookup_mapped_type(source: Dialect, target: Dialect, base_type: &str) -> Option<&'static str> {
    let mapping = pair_mapping(source, target)?;
    mapping.get(&base_type.to_ascii_uppercase()).map(String::as_str)
}

pub fn type_needs_length_params(target: Dialect, mapped_base: &str) -> bool {
    let key = target.type_scala_key().to_ascii_uppercase();
    let Some(set) = type_scala().get(&key) else {
        return false;
    };
    let base = mapped_base
        .split('(')
        .next()
        .unwrap_or(mapped_base)
        .trim()
        .to_ascii_lowercase();
    set.contains(base.as_str())
}

pub fn known_pair_keys() -> Vec<&'static str> {
    let mut keys: Vec<&str> = type_mapping().keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_dataassets_pairs() {
        assert_eq!(type_mapping().len(), 36);
        assert!(pair_mapping(Dialect::Mysql, Dialect::Oracle).is_some());
        assert_eq!(
            lookup_mapped_type(Dialect::Mysql, Dialect::Oracle, "BIGINT"),
            Some("NUMBER(20,0)")
        );
    }

    #[test]
    fn dameng_reuses_oracle_mapping() {
        assert_eq!(
            lookup_mapped_type(Dialect::Mysql, Dialect::Dm, "VARCHAR"),
            lookup_mapped_type(Dialect::Mysql, Dialect::Oracle, "VARCHAR")
        );
    }
}
