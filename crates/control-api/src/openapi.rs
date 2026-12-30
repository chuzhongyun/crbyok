//! Builds the OpenAPI 3.1 document from the manifest.
use serde_json::{json, Map, Value};

use crate::{
    manifest::{self, Method, Operation},
    schema_hash, CONTROL_API_V2_PREFIX, CONTROL_PROTOCOL_VERSION, CONTROL_TOKEN_HEADER,
    IF_MATCH_HEADER,
};

/// The document without the `x-schema-hash` extension, so hashing it cannot
/// recurse.
pub fn document_body() -> Value {
    let components = component_schemas();
    let mut paths = Map::new();
    for operation in manifest::operations() {
        paths.insert(
            operation.path.to_owned(),
            operation_path(operation, &components),
        );
    }
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "CR BYOK Control API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Internal control contract between the embedded backend and the desktop WebView.",
        },
        "servers": [{ "url": CONTROL_API_V2_PREFIX }],
        "security": [{ "controlToken": [] }],
        "paths": Value::Object(paths),
        "components": {
            "securitySchemes": {
                "controlToken": {
                    "type": "apiKey",
                    "in": "header",
                    "name": CONTROL_TOKEN_HEADER,
                }
            },
            "schemas": Value::Object(components),
        },
        "x-control-protocol-version": CONTROL_PROTOCOL_VERSION,
    })
}

/// The published document, including the schema hash clients compare against.
pub fn document() -> Value {
    let mut body = document_body();
    let hash = schema_hash();
    if let Some(object) = body.as_object_mut() {
        object.insert("x-schema-hash".into(), Value::String(hash.to_owned()));
    }
    body
}

pub(crate) fn component_schemas() -> Map<String, Value> {
    let mut components = Map::new();
    for dto in manifest::schemas() {
        let root = (dto.schema)();
        let mut value = serde_json::to_value(&root.schema).expect("root schema serializes");
        rewrite_refs(&mut value);
        components.insert(dto.name.to_owned(), value);
        for (name, schema) in root.definitions {
            let mut value = serde_json::to_value(&schema).expect("nested schema serializes");
            rewrite_refs(&mut value);
            // A nested definition and a root DTO can describe the same record;
            // identical insertions are harmless, conflicting ones would mean
            // two Rust types share a name and need an explicit rename.
            components.entry(name).or_insert(value);
        }
    }
    components
}

fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(Value::String(reference)) = object.get_mut("$ref") {
                if let Some(name) = reference.strip_prefix("#/definitions/") {
                    *reference = format!("#/components/schemas/{name}");
                }
            }
            for nested in object.values_mut() {
                rewrite_refs(nested);
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_refs(item);
            }
        }
        _ => {}
    }
}

fn operation_path(operation: &Operation, components: &Map<String, Value>) -> Value {
    let mut parameters = Vec::new();
    for name in operation.path_params {
        parameters.push(json!({
            "name": name,
            "in": "path",
            "required": true,
            "schema": { "type": "string" },
        }));
    }
    if operation.if_match {
        parameters.push(json!({
            "name": IF_MATCH_HEADER,
            "in": "header",
            "required": true,
            "description": "Revision the mutation was computed from.",
            "schema": { "type": "string" },
        }));
    }
    if let Some(query) = operation.query {
        if let Some(schema) = components.get(query) {
            for parameter in query_parameters(schema) {
                parameters.push(parameter);
            }
        }
    }

    let mut responses = Map::new();
    let success = match operation.response {
        Some(response) => json!({
            "description": "Successful response.",
            "content": {
                "application/json": { "schema": schema_ref(response, operation.nullable_response) }
            }
        }),
        None => json!({ "description": "The operation completed with no body." }),
    };
    let status = if operation.response.is_some() {
        "200"
    } else {
        "204"
    };
    responses.insert(status.into(), success);
    for (code, description, error_code) in [
        (
            "400",
            "The request did not satisfy the contract.",
            "invalid_request",
        ),
        (
            "401",
            "The control session is missing or expired.",
            "unauthorized",
        ),
        ("404", "The addressed record does not exist.", "not_found"),
        (
            "409",
            "The supplied revision is stale.",
            "revision_conflict",
        ),
        ("500", "The backend failed unexpectedly.", "internal"),
    ] {
        responses.insert(
            code.into(),
            json!({
                "description": description,
                "content": {
                    "application/json": { "schema": { "$ref": "#/components/schemas/ControlErrorEnvelope" } }
                },
                "x-error-code": error_code,
            }),
        );
    }

    if operation.path.starts_with("/diagnostics/") {
        for status in [409, 410, 413, 429, 502, 503, 504] {
            responses.insert(
                status.to_string(),
                json!({
            "description": "Diagnostic request failed. See error.details.reason.",
            "content": {"application/json": {"schema":schema_ref("ControlErrorEnvelope",false)}}}),
            );
        }
    }
    let mut method = Map::new();
    method.insert(
        "operationId".into(),
        Value::String(operation.name.to_owned()),
    );
    method.insert(
        "summary".into(),
        Value::String(operation.summary.to_owned()),
    );
    method.insert("tags".into(), json!([operation.topic.key()]));
    method.insert(
        "x-change-topic".into(),
        Value::String(operation.topic.key().to_owned()),
    );
    if !parameters.is_empty() {
        method.insert("parameters".into(), Value::Array(parameters));
    }
    if let Some(body) = operation.body {
        method.insert(
            "requestBody".into(),
            json!({
                "required": true,
                "content": {
                    "application/json": { "schema": { "$ref": format!("#/components/schemas/{body}") } }
                }
            }),
        );
    }
    method.insert("responses".into(), Value::Object(responses));
    json!({ method_key(operation.method): Value::Object(method) })
}

fn method_key(method: Method) -> &'static str {
    match method {
        Method::Get => "get",
        Method::Post => "post",
        Method::Put => "put",
        Method::Delete => "delete",
    }
}

fn schema_ref(name: &str, nullable: bool) -> Value {
    let reference = json!({ "$ref": format!("#/components/schemas/{name}") });
    if nullable {
        json!({ "anyOf": [reference, { "type": "null" }] })
    } else {
        reference
    }
}

fn query_parameters(schema: &Value) -> Vec<Value> {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Vec::new();
    };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    properties
        .iter()
        .map(|(name, schema)| {
            json!({
                "name": name,
                "in": "query",
                "required": required.contains(&name.as_str()),
                "schema": schema,
            })
        })
        .collect()
}
