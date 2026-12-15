//! chrono-cd's public object storage. Signed URLs and the proxy key never
//! leave this transport or appear in a database record.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use md5::{Digest, Md5};

pub(in crate::papers) struct Storage {
    key: reqwest::header::HeaderValue,
    pub(in crate::papers) base_url: String,
    org: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Binding {
    site_org_id: String,
    org_id: String,
    label: String,
    key: String,
}

const ENDPOINT: &str = "https://api.nyxid.ai/api/v1/proxy/s/chrono-cd/api/v1/projects/apps/apps/lean4human/addons/object_storage";
const INVALID_BINDING: &str = "paper_pdf_cdn_config";

impl Storage {
    // verus-boundary dc0af7a489f7d95fa3bab7033fc885da24e42723abb8a106f2c40e48bbf0db43 Parses the secret, checks the site binding via pdf_organization and builds a sensitive header.
    pub(super) fn new(env: &Settings) -> std::result::Result<Self, &'static str> {
        let binding: Binding =
            serde_json::from_str(env.get("PAPER_PDF_CDN_BINDING").ok_or(INVALID_BINDING)?)
                .map_err(|_| INVALID_BINDING)?;
        let site = env
            .get("NYXID_ORG_ID")
            .or_else(|| env.get("L4H_PUBLISHER_ORG_ID"))
            .ok_or(INVALID_BINDING)?;
        let parse = |id: &str| uuid::Uuid::parse_str(id).map_err(|_| INVALID_BINDING);
        let org = parse(&binding.org_id)?;
        if !policy::pdf_organization(
            parse(site)?.as_u128(),
            parse(&binding.site_org_id)?.as_u128(),
            org.as_u128(),
        ) || binding.label.is_empty()
            || !binding
                .label
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || binding.key.trim().is_empty()
        {
            return Err(INVALID_BINDING);
        }
        let mut key =
            reqwest::header::HeaderValue::from_str(&binding.key).map_err(|_| INVALID_BINDING)?;
        key.set_sensitive(true);
        Ok(Self {
            key,
            org: org.to_string(),
            base_url: format!("https://cdn.unidrop.io/{}/lean4human/", binding.label),
        })
    }

    // verus-boundary 49378dfb4532031a1344a01102cfff7f6114389e26d36f77c08c8e7a9b1de7de Builds a scoped request for the fixed chrono-cd storage application.
    fn call(&self, http: &reqwest::Client, method: Method, path: &str) -> reqwest::RequestBuilder {
        http.request(method, format!("{ENDPOINT}/{path}"))
            .query(&[("org_id", &self.org)])
            .header("X-API-Key", self.key.clone())
    }

    // verus-boundary 114cf6e21467718e22a68f357d70c4e52a4a5a86cdc949c4adf8f724b8fe6721 Reconciles the signed upload with the bound storage URL and reports usage.
    pub(super) async fn write(
        &self,
        http: &reqwest::Client,
        sha: &str,
        bytes: Bytes,
        first: bool,
        ownership: &Collection<Document>,
    ) -> Result<()> {
        let path = format!("papers/{sha}.pdf");
        let size = bytes.len();
        let checksum = STANDARD.encode(Md5::digest(&bytes));
        let mut created = false;
        if first {
            let reply=self.call(http,Method::POST,"uploads").json(&json!({"files":[{
                "path":path,"content_type":"application/pdf","size":size,"md5":checksum,"cache_control":"public, max-age=60"
            }]})).send().await.map_err(|_|UNAVAILABLE)?;
            if reply.status() != StatusCode::CONFLICT {
                let data = reply
                    .error_for_status()
                    .map_err(|_| UNAVAILABLE)?
                    .json::<Value>()
                    .await
                    .map_err(|_| UNAVAILABLE)?;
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
                let put = put
                    .body(bytes.clone())
                    .send()
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                if put.status() != StatusCode::PRECONDITION_FAILED {
                    put.error_for_status().map_err(|_| UNAVAILABLE)?;
                    // Persist ownership before the object list or usage report
                    // can fail. A recovered upload can then be withdrawn.
                    ownership
                        .update_one(
                            doc! {"_id":format!("{}{path}",self.base_url)},
                            doc! {"$set":{"owned":true}},
                        )
                        .await?;
                    created = true;
                }
            }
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
        let url = confirmed_url(&objects, &self.base_url, &path, size, &checksum)?;
        // A catalog object belongs to its existing publisher. Check its actual
        // content before sharing it and never claim ownership after a conflict.
        if !created {
            let mut remote = http
                .get(url)
                .timeout(Duration::from_secs(90))
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|_| UNAVAILABLE)?;
            let mut offset = 0;
            while let Some(chunk) = remote.chunk().await.map_err(|_| UNAVAILABLE)? {
                let end = offset + chunk.len();
                if bytes.get(offset..end) != Some(chunk.as_ref()) {
                    return Err(CONFLICT);
                }
                offset = end;
            }
            if offset != size {
                return Err(CONFLICT);
            }
        }
        self.call(http, Method::POST, "uploads/complete")
            .json(&json!({}))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| UNAVAILABLE)?;
        Ok(())
    }

    // verus-boundary 34d5628290a6a3da2b663fd6366e3ae8af0e436b355d1bd7b0b1dcc64aadf6bf Calls the object deletion API and maps its HTTP status to a retryable result.
    pub(super) async fn delete(&self, http: &reqwest::Client, sha: &str) -> Result<()> {
        let path = format!("papers/{sha}.pdf");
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

// verus-boundary ed330213c729c79a7e96e855ab1890db66a4ccd827dfc0965981fd90856e82d3 Decodes the exact bound URL and checks remote metadata with pdf_object.
fn confirmed_url(data: &Value, base: &str, path: &str, size: usize, md5: &str) -> Result<String> {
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
        .filter(|url| *url == format!("{base}{path}"))
        .map(String::from)
        .ok_or(UNAVAILABLE)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITE: &str = "11111111-1111-4111-8111-111111111111";
    const FILES: &str = "22222222-2222-4222-8222-222222222222";

    fn settings(site: &str, files: &str) -> Settings {
        Settings::from([
            ("NYXID_ORG_ID".into(), SITE.into()),
            ("PAPER_PDF_STORAGE".into(), "chrono-cd".into()),
            (
                "PAPER_PDF_CDN_BINDING".into(),
                json!({
                    "siteOrgId":site,"orgId":files,"label":"paper-stage","key":"fixture"
                })
                .to_string(),
            ),
        ])
    }

    #[test]
    fn file_requests_use_only_the_bound_storage_organization() {
        let mut env = settings(SITE, FILES);
        let http = reqwest::Client::new();
        for name in ["NYXID_ORG_ID", "L4H_PUBLISHER_ORG_ID"] {
            env.remove("NYXID_ORG_ID");
            env.insert(name.into(), SITE.into());
            let storage = Storage::new(&env).unwrap();
            for (method, path) in [
                (Method::GET, "objects"),
                (Method::POST, "uploads"),
                (Method::POST, "uploads/complete"),
                (Method::DELETE, "objects"),
            ] {
                let req = storage.call(&http, method.clone(), path).build().unwrap();
                assert_eq!(req.method(), method);
                assert_eq!(req.url().as_str(), format!("https://api.nyxid.ai/api/v1/proxy/s/chrono-cd/api/v1/projects/apps/apps/lean4human/addons/object_storage/{path}?org_id={FILES}"));
                assert!(req.headers().contains_key("X-API-Key"));
            }
        }
    }

    #[test]
    fn mismatched_sites_and_malformed_bindings_cannot_start_uploads() {
        for (site, files) in [
            (FILES, SITE),
            (SITE, SITE),
            (SITE, "invalid"),
            (SITE, ""),
            (SITE, "00000000-0000-0000-0000-000000000000"),
        ] {
            assert!(super::super::Storage::new(&settings(site, files)).is_err());
        }
        for (field, bad) in [("label", "../other"), ("key", ""), ("key", "bad\nheader")] {
            let mut env = settings(SITE, FILES);
            let key = "PAPER_PDF_CDN_BINDING";
            let mut data: Value = serde_json::from_str(&env[key]).unwrap();
            data[field] = json!(bad);
            env.insert(key.into(), data.to_string());
            assert!(Storage::new(&env).is_err());
        }
        let mut env = settings(SITE, FILES);
        env.remove("NYXID_ORG_ID");
        assert!(Storage::new(&env).is_err());
        env.remove("PAPER_PDF_CDN_BINDING");
        assert!(Storage::new(&env).is_err());
        env.remove("PAPER_PDF_STORAGE");
        assert!(!super::super::Storage::new(&env).unwrap().enabled);
    }

    #[test]
    fn request_construction_latency() {
        let storage = Storage::new(&settings(SITE, FILES)).unwrap();
        let http = reqwest::Client::new();
        let mut times = Vec::with_capacity(1000);
        for _ in 0..1000 {
            let start = std::time::Instant::now();
            let req = storage.call(&http, Method::GET, "objects").build().unwrap();
            times.push(start.elapsed());
            assert_eq!(
                req.url().query(),
                Some("org_id=22222222-2222-4222-8222-222222222222")
            );
        }
        times.sort_unstable();
        println!("1000 file requests built, p95 {:?}", times[949]);
        assert!(times[949] < Duration::from_millis(1));
    }
    #[test]
    fn incomplete_or_different_objects_do_not_finish_a_transfer() {
        let path = "papers/test.pdf";
        let base = "https://cdn.unidrop.io/owner/lean4human/";
        let url = format!("{base}{path}");
        let mut data = json!({"objects":[{"path":path,"size":42,"md5":"digest","content_type":"application/pdf","url":url}]});
        assert_eq!(confirmed_url(&data, base, path, 42, "digest").unwrap(), url);
        assert!(confirmed_url(&data, base, path, 42, "other").is_err());
        assert!(confirmed_url(&data, base, path, 41, "digest").is_err());
        assert!(confirmed_url(&data, base, "papers/test", 42, "digest").is_err());
        assert!(confirmed_url(&json!({"objects":[]}), base, path, 42, "digest").is_err());
        data["objects"][0]["url"] =
            json!("https://cdn.unidrop.io/other/lean4human/papers/test.pdf");
        assert!(confirmed_url(&data, base, path, 42, "digest").is_err());
        data["objects"][0]["url"] = json!("https://cdn.unidrop.io.evil.test/papers/test.pdf");
        assert!(confirmed_url(&data, base, path, 42, "digest").is_err());
    }
}
