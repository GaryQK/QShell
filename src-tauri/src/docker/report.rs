//! Cancellable, read-only Docker reports. Do not send inspection credentials,
//! mount paths, build descriptions or registry responses to the webview.
use super::{Connection, Docker, Error, Method, Result, Sudo};
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Query {
    Usage,
    Original { container: String },
    LogTty { container: String },
    Digest { reference: String },
}

impl Query {
    fn path(&self) -> Result<String> {
        match self {
            Self::Usage => Ok("/system/df".into()),
            Self::Original { container } | Self::LogTty { container }
                if container.len() == 64 && container.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                Ok(format!("/containers/{container}/json"))
            }
            Self::Digest { reference } => {
                let path = format!("/distribution/{reference}/json");
                if super::distribution_path(&path) {
                    return Ok(path);
                }
                Err(Error::Invalid("invalid image reference".into()))
            }
            _ => Err(Error::Invalid("invalid container ID".into())),
        }
    }

    pub async fn run(
        &self,
        docker: &Docker,
        ssh: &Arc<Connection>,
        sudo: &Sudo,
        target: &str,
    ) -> Result<Value> {
        let path = self.path()?;
        if matches!(self, Self::Digest { .. }) {
            return docker
                .call(ssh, sudo, target, Method::GET, &path, None)
                .await;
        }
        let (seconds, limit) = match self {
            Self::Usage => (60, 16 * 1024 * 1024),
            _ => (12, 1024 * 1024),
        };
        tokio::time::timeout(Duration::from_secs(seconds), async {
            let (reply, link) = docker.send(ssh, sudo, target, Method::GET, &path, None)
                .await?;
            let bytes = http_body_util::Limited::new(reply.into_body(), limit)
                .collect()
                .await
                .map_err(|e| Error::Command(e.to_string()))?
                .to_bytes();
            docker.park(target, link).await;
            self.select(&serde_json::from_slice(&bytes)?)
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    fn select(&self, data: &Value) -> Result<Value> {
        match self {
            Self::Original { container } if data["Id"].as_str() == Some(container) => Ok(json!({
                "tag": data["Config"]["Image"].as_str(), "imageId": data["Image"].as_str()
            })),
            Self::LogTty { container } if data["Id"].as_str() == Some(container) => {
                data["Config"]["Tty"].as_bool().map(Value::Bool).ok_or(Error::Conflict)
            }
            Self::Usage => usage(data),
            _ => Err(Error::Conflict),
        }
    }
}

// Only explicit zero references qualify. Missing counters, -1 and invalid sizes
// remain unknown. A stopped container still protects its volumes and image.
fn usage(data: &Value) -> Result<Value> {
    let mut report = serde_json::Map::new();
    for (key, field) in [
        ("images", "Images"),
        ("containers", "Containers"),
        ("volumes", "Volumes"),
        ("cache", "BuildCache"),
    ] {
        let Some(items) = data.get(field).and_then(Value::as_array) else {
            continue;
        };
        let mut rows = Vec::new();
        let mut uncertain = 0;
        for item in items {
            let (eligible, label, size) = match key {
                "images" => {
                    let unique = item["Size"]
                        .as_u64()
                        .zip(item["SharedSize"].as_u64())
                        .and_then(|(s, shared)| s.checked_sub(shared));
                    let label = item["RepoTags"][0]
                        .as_str()
                        .filter(|t| *t != "<none>:<none>");
                    (item["Containers"].as_u64().map(|n| n == 0), label, unique)
                }
                "containers" => {
                    let stopped = match item["State"].as_str() {
                        Some("exited" | "created" | "dead") => Some(true),
                        Some("running" | "paused" | "restarting" | "removing") => Some(false),
                        _ => None,
                    };
                    (
                        stopped,
                        item["Names"][0].as_str().map(|s| s.trim_start_matches('/')),
                        item["SizeRw"].as_u64(),
                    )
                }
                "volumes" => {
                    let info = &item["UsageData"];
                    (
                        info["RefCount"].as_u64().map(|n| n == 0),
                        item["Name"].as_str(),
                        info["Size"].as_u64(),
                    )
                }
                _ => {
                    // Do not add shared build records to an image-layer estimate.
                    let unused = match (item["InUse"].as_bool(), item["Shared"].as_bool()) {
                        (Some(true), _) | (_, Some(true)) => Some(false),
                        (Some(false), Some(false)) => Some(true),
                        _ => None,
                    };
                    (unused, None, item["Size"].as_u64())
                }
            };
            let id = item["Id"]
                .as_str()
                .or_else(|| item["ID"].as_str())
                .or(label)
                .unwrap_or_default();
            if eligible.is_none() || (eligible == Some(true) && id.is_empty()) {
                uncertain += 1;
                continue;
            }
            if eligible == Some(true) {
                rows.push(json!({"id": id, "label": label, "bytes": size}));
            }
        }
        report.insert(
            key.into(),
            json!({"total":items.len(), "uncertain":uncertain, "rows":rows}),
        );
    }
    if report.is_empty() {
        return Err(Error::Unsupported("Docker disk usage"));
    }
    Ok(Value::Object(report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_probe_returns_only_the_verified_tty_flag() {
        let id = "b".repeat(64);
        let query = Query::LogTty { container: id.clone() };
        assert_eq!(query.path().unwrap(), format!("/containers/{id}/json"));
        for tty in [false, true] {
            let raw = json!({"Id":id,"Config":{"Tty":tty,"Env":["secret"]}});
            assert_eq!(query.select(&raw).unwrap(), Value::Bool(tty));
        }
        assert!(query.select(&json!({"Id":id})).is_err());
        assert!(query.select(&json!({"Id":"another","Config":{"Tty":true}})).is_err());
        assert!(Query::LogTty { container: "web".into() }.path().is_err());
    }

    #[test]
    fn restricted_paths_and_minimal_inspection() {
        let id = "a".repeat(64);
        let query = Query::Original {
            container: id.clone(),
        };
        assert_eq!(query.path().unwrap(), format!("/containers/{id}/json"));
        assert!(Query::Original {
            container: "../images".into()
        }
        .path()
        .is_err());
        assert!(Query::Digest {
            reference: "host/repo:tag?x".into()
        }
        .path()
        .is_err());
        assert!(query.select(&json!({"Id":"other"})).is_err());
        let raw = json!({"Id":id,"Image":"base", "Config":{"Image":"web","Env":["secret"]}});
        assert_eq!(
            query.select(&raw).unwrap(),
            json!({"tag":"web","imageId":"base"})
        );
    }

    #[test]
    fn omits_referenced_objects_and_unknown_reference_counts() {
        let report = usage(&json!({
            "Images":[{"Id":"old","Size":100,"SharedSize":60,"Containers":0}, {"Id":"bound","Containers":1}, {"Id":"unknown","Containers":-1}],
            "Containers":[{"Id":"web","State":"paused"},{"Id":"job","State":"exited","SizeRw":9,"Command":"secret"}],
            "Volumes":[{"Name":"data","UsageData":{"RefCount":0,"Size":-1}}, {"Name":"protected","UsageData":{"RefCount":1}}, {"Name":"mystery"}],
            "BuildCache":[{"ID":"a","Shared":false,"InUse":false,"Size":5},{"ID":"b","Shared":true,"InUse":false},{"ID":"c","InUse":true}]
        })).unwrap();
        assert_eq!(
            report["images"]["rows"],
            json!([{"id":"old","label":null,"bytes":40}])
        );
        assert_eq!(report["images"]["uncertain"], 1);
        assert_eq!(
            report["containers"]["rows"],
            json!([{"id":"job","label":null,"bytes":9}])
        );
        assert_eq!(
            report["volumes"]["rows"],
            json!([{"id":"data","label":"data","bytes":null}])
        );
        assert_eq!(report["volumes"]["uncertain"], 1);
        assert_eq!(
            report["cache"]["rows"],
            json!([{"id":"a","label":null,"bytes":5}])
        );
    }

    #[test]
    fn missing_categories_are_not_zero_and_shared_layers_cannot_underflow() {
        assert!(usage(&json!({})).is_err());
        let result = usage(
            &json!({"Volumes":null,"Images":[{"Id":"x","Size":2,"SharedSize":5,"Containers":0}]}),
        )
        .unwrap();
        assert!(result.get("volumes").is_none());
        assert!(result["images"]["rows"][0]["bytes"].is_null());
    }
}
