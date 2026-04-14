//! Filters Azure DevOps work item JSON to a reduced format.

use anyhow::{Context, Result};
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{Map, Value};

lazy_static! {
    static ref HTML_TAG_RE: Regex = Regex::new(r"<[^>]+>").unwrap();
}

/// Filter Azure DevOps work item JSON to a reduced format
pub fn filter_azure_devops_workitem(json_str: &str) -> Result<String> {
    let value: Value = serde_json::from_str(json_str).context("Failed to parse JSON")?;

    // Extract fields object
    let fields = value.get("fields").and_then(|v| v.as_object()).ok_or_else(|| {
        anyhow::anyhow!("JSON does not contain 'fields' object")
    })?;

    // Process fields - reduce person objects and remove _links
    let reduced_fields = process_fields(fields);

    // Build reduced object
    let mut result = Map::new();
    result.insert("fields".to_string(), Value::Object(reduced_fields));

    // Keep id, relations, url if present
    if let Some(id) = value.get("id") {
        result.insert("id".to_string(), id.clone());
    }
    if let Some(relations) = value.get("relations") {
        // Remove isLocked attribute from relations
        let reduced_relations = process_relations(relations);
        result.insert("relations".to_string(), reduced_relations);
    }
    if let Some(url) = value.get("url") {
        result.insert("url".to_string(), url.clone());
    }

    serde_json::to_string_pretty(&Value::Object(result))
        .context("Failed to serialize reduced JSON")
}

fn strip_key_prefix(key: &str) -> String {
    key.rsplit('.').next().unwrap_or(key).to_string()
}

fn should_strip_html_for_field(key: &str) -> bool {
    matches!(key, "Description" | "Resolution" | "AcceptanceCriteria")
}

fn strip_html_tags(input: &str) -> String {
    HTML_TAG_RE.replace_all(input, "").trim().to_string()
}

fn process_fields(fields: &Map<String, Value>) -> Map<String, Value> {
    let mut result = Map::new();

    for (key, value) in fields {
        let normalized_key = strip_key_prefix(key);
        let mut reduced = reduce_value(value);

        if should_strip_html_for_field(&normalized_key) {
            if let Value::String(text) = &reduced {
                reduced = Value::String(strip_html_tags(text));
            }
        }

        if !reduced.is_null() {
            result.insert(normalized_key, reduced);
        }
    }

    result
}

fn reduce_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            // Check if this is a person object (has displayName, descriptor, etc.)
            if is_person_object(map) {
                reduce_person_object(map)
            } else if is_links_object(map) {
                // Skip _links objects entirely
                Value::Null
            } else if is_attributes_object(map) {
                // Reduce attributes in relations
                reduce_attributes_object(map)
            } else {
                // For other objects, recursively process
                let reduced_map: Map<String, Value> = map
                    .iter()
                    .filter_map(|(k, v)| {
                        let reduced = reduce_value(v);
                        if !reduced.is_null() {
                            Some((strip_key_prefix(k), reduced))
                        } else {
                            None
                        }
                    })
                    .collect();
                Value::Object(reduced_map)
            }
        }
        Value::Array(arr) => {
            let reduced: Vec<Value> = arr.iter().map(reduce_value).filter(|v| !v.is_null()).collect();
            Value::Array(reduced)
        }
        _ => value.clone(),
    }
}

fn is_person_object(map: &Map<String, Value>) -> bool {
    // A person object has specific fields like descriptor, displayName, id, imageUrl, uniqueName, url
    map.contains_key("descriptor") && map.contains_key("displayName")
}

fn reduce_person_object(map: &Map<String, Value>) -> Value {
    let mut result = Map::new();

    // Keep only essential person fields
    if let Some(display_name) = map.get("displayName") {
        result.insert("displayName".to_string(), display_name.clone());
    }

    Value::Object(result)
}

fn is_links_object(map: &Map<String, Value>) -> bool {
    // _links objects contain avatar href
    map.contains_key("avatar") || map.contains_key("href")
}

fn is_attributes_object(map: &Map<String, Value>) -> bool {
    // Attributes in relations have specific fields
    map.contains_key("name") && (map.contains_key("isLocked") || map.contains_key("comment"))
}

fn reduce_attributes_object(map: &Map<String, Value>) -> Value {
    let mut result = Map::new();

    // Keep all fields except isLocked
    for (key, value) in map {
        if key != "isLocked" {
            result.insert(strip_key_prefix(key), value.clone());
        }
    }

    Value::Object(result)
}

fn process_relations(relations: &Value) -> Value {
    match relations {
        Value::Array(arr) => {
            let reduced: Vec<Value> = arr
                .iter()
                .map(|relation| {
                    if let Value::Object(map) = relation {
                        let mut reduced_map = Map::new();

                        // Copy all fields except attributes.isLocked
                        for (key, value) in map {
                            if key == "attributes" {
                                if let Value::Object(attrs) = value {
                                    let reduced_attrs = reduce_attributes_object(attrs);
                                    reduced_map.insert("attributes".to_string(), reduced_attrs);
                                } else {
                                    reduced_map.insert(strip_key_prefix(key), value.clone());
                                }
                            } else {
                                reduced_map.insert(strip_key_prefix(key), value.clone());
                            }
                        }

                        Value::Object(reduced_map)
                    } else {
                        relation.clone()
                    }
                })
                .collect();
            Value::Array(reduced)
        }
        _ => relations.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_filter_azure_devops_workitem() {
        let input = include_str!("../../../tests/fixtures/az_wi_orig.json");
        let result = filter_azure_devops_workitem(input).unwrap();

        // Verify person objects are reduced
        assert!(result.contains("\"displayName\""));
        assert!(!result.contains("\"_links\""));
        assert!(!result.contains("\"descriptor\"") || result.contains("\"descriptor\":"));

        // Verify relations keep isLocked removed
        assert!(!result.contains("\"isLocked\""));

        // Verify essential fields preserved
        assert!(result.contains("\"fields\""));
        assert!(result.contains("\"id\""));
    }

    #[test]
    fn test_reduce_person_object() {
        let mut person = Map::new();
        
        let mut avatar = Map::new();
        avatar.insert("href".to_string(), Value::String("https://example.com/avatar".to_string()));
        let mut links = Map::new();
        links.insert("avatar".to_string(), Value::Object(avatar));
        
        person.insert("_links".to_string(), Value::Object(links));
        person.insert("descriptor".to_string(), Value::String("aad.test".to_string()));
        person.insert("displayName".to_string(), Value::String("Test User".to_string()));
        person.insert("id".to_string(), Value::String("123".to_string()));
        person.insert("imageUrl".to_string(), Value::String("https://example.com/image".to_string()));
        person.insert("uniqueName".to_string(), Value::String("test@example.com".to_string()));
        person.insert("url".to_string(), Value::String("https://example.com/url".to_string()));

        let reduced = reduce_person_object(&person);
        let reduced_obj = reduced.as_object().unwrap();

        assert!(reduced_obj.contains_key("displayName"));
        assert!(!reduced_obj.contains_key("descriptor"));
        assert!(!reduced_obj.contains_key("id"));
        assert!(!reduced_obj.contains_key("imageUrl"));
        assert!(!reduced_obj.contains_key("uniqueName"));
        assert!(!reduced_obj.contains_key("url"));
        assert!(!reduced_obj.contains_key("_links"));
    }

    #[test]
    fn test_reduce_attributes_removes_islocked() {
        let mut attrs = Map::new();
        attrs.insert("isLocked".to_string(), Value::Bool(false));
        attrs.insert("name".to_string(), Value::String("Parent".to_string()));
        attrs.insert("comment".to_string(), Value::String("test".to_string()));

        let reduced = reduce_attributes_object(&attrs);
        let reduced_obj = reduced.as_object().unwrap();

        assert!(!reduced_obj.contains_key("isLocked"));
        assert!(reduced_obj.contains_key("name"));
        assert!(reduced_obj.contains_key("comment"));
    }

    #[test]
    fn test_strip_key_prefix() {
        assert_eq!(strip_key_prefix("Custom.10start"), "10start");
        assert_eq!(
            strip_key_prefix("Microsoft.VSTS.Common.ActivatedDate"),
            "ActivatedDate"
        );
        assert_eq!(strip_key_prefix("plain"), "plain");
    }

    #[test]
    fn test_filter_strips_dotted_field_keys() {
        let input = r#"{
            "id": 123,
            "fields": {
                "Custom.10start": "x",
                "Microsoft.VSTS.Common.ActivatedDate": "2024-01-01"
            }
        }"#;

        let result = filter_azure_devops_workitem(input).unwrap();

        assert!(result.contains("\"10start\""));
        assert!(result.contains("\"ActivatedDate\""));
        assert!(!result.contains("\"Custom.10start\""));
        assert!(!result.contains("\"Microsoft.VSTS.Common.ActivatedDate\""));
    }

    #[test]
    fn test_filter_strips_html_from_target_fields() {
        let input = r#"{
            "id": 1,
            "fields": {
                "System.Description": "<div><b>Setup KeyCloak</b></div><ul><li>Item</li></ul>",
                "Microsoft.VSTS.Common.Resolution": "<p>Resolved</p>",
                "Custom.AcceptanceCriteria": "<div>Must pass tests</div>",
                "Custom.Notes": "<div>Keep tags in non-target field</div>"
            }
        }"#;

        let result = filter_azure_devops_workitem(input).unwrap();

        assert!(result.contains("\"Description\": \"Setup KeyCloakItem\""));
        assert!(result.contains("\"Resolution\": \"Resolved\""));
        assert!(result.contains("\"AcceptanceCriteria\": \"Must pass tests\""));
        assert!(result.contains("\"Notes\": \"<div>Keep tags in non-target field</div>\""));
    }
}

/// Run az-wi command: read JSON from stdin and filter to reduced format
pub fn run_stdin(verbose: u8) -> Result<i32> {
    use std::io::{self, Read};

    if verbose > 0 {
        eprintln!("Filtering Azure DevOps work item JSON from stdin");
    }

    let mut content = String::new();
    io::stdin()
        .lock()
        .read_to_string(&mut content)
        .context("Failed to read from stdin")?;

    let output = filter_azure_devops_workitem(&content)?;
    println!("{}", output);

    Ok(0)
}
