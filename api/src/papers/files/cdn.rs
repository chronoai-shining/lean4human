//! chrono-cd's public object storage. Signed URLs and the proxy key never
//! leave this transport or appear in a database record.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use md5::{Digest, Md5};

pub(super) struct Storage {
    key: String,
    endpoint: String,
    org: String,
}

impl Storage {
    // verus-boundary c61ba352a1c821a817c57e76ce2773340bd1030686354ec399016b15d0fa5635 Reads scoped application settings and encodes the chrono-cd service URL.
    pub(super) fn new(env: &Settings) -> std::result::Result<Self, &'static str> {
        let required = |name| {
            env.get(name)
                .filter(|v| !v.trim().is_empty())
                .cloned()
                .ok_or("paper_pdf_cdn_config")
        };
        let key = required("PAPER_PDF_CDN_KEY")?;
        let org = required("NYXID_ORG_ID")?;
        let app = required("PAPER_PDF_CDN_APP")?;
        let project = required("PAPER_PDF_CDN_PROJECT")?;
        let mut url =
            url::Url::parse("https://api.nyxid.ai/api/v1/proxy/s/chrono-cd/api/v1/projects")
                .map_err(|_| "paper_pdf_cdn_config")?;
        url.path_segments_mut()
            .map_err(|_| "paper_pdf_cdn_config")?
            .extend([project.as_str(), "apps", &app, "addons", "object_storage"]);
        Ok(Self {
            key,
            org,
            endpoint: url.into(),
        })
    }

    // verus-boundary 4c431065420416359d687abcce755a62b29967812a1b5ae8e4456536b2625fc2 Builds the scoped NyxID request with the server's storage credential.
    fn call(&self, http: &reqwest::Client, method: Method, path: &str) -> reqwest::RequestBuilder {
        http.request(method, format!("{}/{path}", self.endpoint))
            .query(&[("org_id", &self.org)])
            .header("X-API-Key", &self.key)
    }

    // verus-boundary b0c8e53c754df2de5b1cb2e1985d653fc628943c1590447b5412a1a8922d5d0a Obtains a signed upload link and reconciles object metadata through chrono-cd before completing usage accounting.
    pub(super) async fn write(
        &self,
        http: &reqwest::Client,
        id: ObjectId,
        bytes: Bytes,
        first: bool,
    ) -> Result<String> {
        let path = format!("papers/{id}.pdf");
        let size = bytes.len();
        let checksum = STANDARD.encode(Md5::digest(&bytes));
        if first {
            let data=self.call(http,Method::POST,"uploads").json(&json!({"files":[{
                "path":path,"content_type":"application/pdf","size":size,"md5":checksum,"cache_control":"public, max-age=60"
            }]})).send().await.and_then(reqwest::Response::error_for_status).map_err(|_|UNAVAILABLE)?
                .json::<Value>().await.map_err(|_|UNAVAILABLE)?;
            let link = &data["uploads"][0];
            if link["path"] != path || link["method"] != "PUT" {
                return Err(UNAVAILABLE);
            }
            let url = link["url"]
                .as_str()
                .filter(|s| s.starts_with("https://"))
                .ok_or(UNAVAILABLE)?;
            let mut put = http.put(url).timeout(Duration::from_secs(90));
            for (name, value) in link["headers"].as_object().ok_or(UNAVAILABLE)? {
                put = put.header(name, value.as_str().ok_or(UNAVAILABLE)?);
            }
            put.body(bytes)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|_| UNAVAILABLE)?;
        }
        // Retrying a transfer never issues a second PUT. Only a matching
        // object can finish a previously interrupted receipt.
        let objects = self
            .call(http, Method::GET, "objects")
            .query(&[("prefix", &path)])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| UNAVAILABLE)?
            .json::<Value>()
            .await
            .map_err(|_| UNAVAILABLE)?;
        let url = confirmed_url(&objects, &path, size, &checksum)?;
        self.call(http, Method::POST, "uploads/complete")
            .json(&json!({}))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| UNAVAILABLE)?;
        Ok(url)
    }

    // verus-boundary 69cf5841c6abb50dcdfaaf813e2d83c8286ffa9524cdd22af4248daf8bbeac48 Calls the object deletion API and maps its HTTP status to a retryable result.
    pub(super) async fn delete(&self, http: &reqwest::Client, id: ObjectId) -> Result<()> {
        let path = format!("papers/{id}.pdf");
        let reply = self
            .call(http, Method::DELETE, "objects")
            .query(&[("path", path)])
            .send()
            .await
            .map_err(|_| UNAVAILABLE)?;
        match reply.status() {
            StatusCode::NO_CONTENT | StatusCode::NOT_FOUND => Ok(()),
            _ => Err(UNAVAILABLE),
        }
    }
}

// verus-boundary f17b14356b4a162b34e6a09a049b3b1da41953544ce940cc0a856bc2b0a1b454 Parses the chrono-cd object response and validates its size, type and digest with pdf_object.
fn confirmed_url(data: &Value, path: &str, size: usize, md5: &str) -> Result<String> {
    let item = data["objects"]
        .as_array()
        .and_then(|items| items.iter().find(|v| v["path"] == path))
        .ok_or(UNAVAILABLE)?;
    if !policy::pdf_object(
        size as u64,
        item["size"].as_u64().ok_or(CONFLICT)?,
        item["content_type"] == "application/pdf",
        item["md5"] == md5,
    ) {
        return Err(CONFLICT);
    }
    item["url"]
        .as_str()
        .filter(|url| {
            url.starts_with("https://cdn.unidrop.io/") && url.ends_with(&format!("/{path}"))
        })
        .map(String::from)
        .ok_or(UNAVAILABLE)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_or_different_objects_do_not_finish_a_transfer() {
        let path = "papers/test.pdf";
        let url = format!("https://cdn.unidrop.io/owner/app/{path}");
        let mut data = json!({"objects":[{"path":path,"size":42,"md5":"digest","content_type":"application/pdf","url":url}]});
        assert_eq!(confirmed_url(&data, path, 42, "digest").unwrap(), url);
        assert!(confirmed_url(&data, path, 42, "other").is_err());
        assert!(confirmed_url(&data, path, 41, "digest").is_err());
        assert!(confirmed_url(&data, "papers/test", 42, "digest").is_err());
        assert!(confirmed_url(&json!({"objects":[]}), path, 42, "digest").is_err());
        data["objects"][0]["url"] = json!("https://cdn.unidrop.io.evil.test/papers/test.pdf");
        assert!(confirmed_url(&data, path, 42, "digest").is_err());
    }
}
