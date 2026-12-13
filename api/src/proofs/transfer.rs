//! Relay an authorized fork request to the topic's same-repository maintenance CI.
use super::*;

const PREFIX: &str = "chore/template-";

// verus-boundary 51e81eec4f6305767a7219c9c056ca5ec82b5f9adc61ccbd5ca5e02671bdb145 Decodes the explicit template ref using the Git digest and numeric GitHub ID validators.
fn parse(branch: &str) -> Option<(&str, Option<(u64, &str)>)> {
    let suffix = branch.strip_prefix(PREFIX)?;
    let (revision, source) = match suffix.split_once("-pr-") {
        Some((revision, value)) => {
            let (number, head) = value.split_once('-')?;
            if !github::valid_id(number) || head.len() != 40 || !sha(head) {
                return None;
            }
            (revision, Some((number.parse().ok()?, head)))
        }
        None => (suffix, None),
    };
    (revision.len() == 40 && sha(revision)).then_some((revision, source))
}

// verus-boundary 65ec4e5e0496da836e38f15d77d36061b10d958ab323136758b0b84ed44ca46f Extracts the GitHub template revision for book_template::latest.
pub(super) fn requested_template(branch: &str) -> Option<&str> {
    parse(branch).map(|(revision, _)| revision)
}

// verus-boundary fc2e66e14847accbbe44893f84dc288f25fd40d4db70ed506c56c9df4c8eb14e Recognizes the fork request ref distinct from a generated topic ref.
pub(super) fn fork_request(branch: &str) -> bool {
    matches!(parse(branch), Some((_, None)))
}

// verus-boundary 96825cecee5c75740df502255ccb1da66ad4008dc8076b21d75891e782aefe95 Compares the authenticated GitHub author with the bot of the configured topic installation.
pub(super) fn app_pull(author: &PullAuthor, branch: &str) -> bool {
    matches!(parse(branch), Some((_, Some(_))))
        && author.id > 0
        && author
            .login
            .as_deref()
            .is_some_and(|login| login.strip_suffix("[bot]") == Some(github::repository_owner()))
}

// verus-boundary eb7b35108737ce57b5b3829df5435e864637acebfb47bc855269bfb76057f6e2 Re-reads the original GitHub fork and checks the exact pull, base, head and live contributor rights before merge.
pub(super) async fn check_transfer(
    access: &ProofAccess<'_>,
    slug: &str,
    repository: u64,
    owner: &str,
    current: &CanonicalPull,
) -> Verification<bool> {
    let pull = &current.pull;
    if !app_pull(&current.user, &pull.head.branch) {
        return Ok(false);
    }
    let Some((revision, Some((number, head)))) = parse(&pull.head.branch) else {
        return Err(INVALID_UPGRADE);
    };
    if pull.head.repo.id != repository || pull.head.sha != head || number == pull.number {
        return Err(INVALID_UPGRADE);
    }
    #[derive(Deserialize)]
    struct Source {
        #[serde(flatten)]
        current: CanonicalPull,
        draft: bool,
    }
    let Source {
        current: source,
        draft,
    }: Source = json(access.request(Method::GET, &format!("repos/{slug}/pulls/{number}"))).await?;
    if draft
        || source.pull.number != number
        || source.state.as_deref() != Some("open")
        || source.pull.base.repo.id != repository
        || source.pull.base.branch != "main"
        || source.pull.base.sha != pull.base.sha
        || source.pull.head.repo.id == 0
        || source.pull.head.repo.id == repository
        || source.pull.head.branch != format!("{PREFIX}{revision}")
        || source.pull.head.sha != head
        || source.user.id == 0
        || !source.user.can_update(access, slug, owner).await?
    {
        return Err(INVALID_UPGRADE);
    }
    Ok(true)
}

// verus-boundary d7aca6fc63caef5fa7fb78469168da4d79e7d1e006ff71454d0bdea790a9893b Reads the exact GitHub commit and official template trees, then passes only a single verified commit to the installation writer.
pub(super) async fn forward(
    registration: &Registration,
    access: &ProofAccess<'_>,
    slug: &str,
    repository: u64,
    number: u64,
    base: &str,
    head: &PullRef,
) -> Verification<()> {
    let revision = requested_template(&head.branch).ok_or(INVALID_UPGRADE)?;
    let sha_head = head.sha.as_str();
    if !sha(sha_head) || sha_head.len() != 40 || number == 0 || !sha(base) {
        return Err(INVALID_UPGRADE);
    }
    let prefix = format!("repos/{slug}");
    let commit: Value =
        json(access.request(Method::GET, &format!("{prefix}/git/commits/{sha_head}"))).await?;
    if commit["sha"] != sha_head
        || !matches!(commit["parents"].as_array().map(Vec::as_slice), Some([parent]) if parent["sha"] == base)
    {
        return Err(INVALID_UPGRADE);
    }
    book_template::latest(access, slug, base, sha_head, revision).await?;
    if protected_main(access, slug, repository).await? != base {
        return Err("topic_main_mismatch");
    }

    publish(
        &registration.installation_id,
        access,
        slug,
        repository,
        number,
        base,
        head,
    )
    .await
}

// verus-boundary 0fa785846b7d6dcb56baad75e59aa17413bbf59ec3eb131058dfdf0bf80bdb4a Creates a topic-local reference and PR, reconciling redeliveries and uncertain GitHub writes by the source PR and verified SHA.
async fn publish(
    installation: &str,
    access: &ProofAccess<'_>,
    slug: &str,
    repository: u64,
    number: u64,
    base: &str,
    head: &PullRef,
) -> Verification<()> {
    let revision = requested_template(&head.branch).ok_or(INVALID_UPGRADE)?;
    let sha_head = head.sha.as_str();
    let prefix = format!("repos/{slug}");
    let branch = format!("{}-pr-{number}-{sha_head}", head.branch);
    let pulls = format!("{prefix}/pulls");
    let owner = github::repository_owner();
    let prior: Vec<Value> = json(access.request(Method::GET, &pulls).query(&[
        ("head", format!("{owner}:{branch}")),
        ("base", "main".into()),
        ("state", "all".into()),
    ]))
    .await?;
    if let Some(existing) = prior.first() {
        if existing["head"]["sha"] != sha_head
            || existing["head"]["repo"]["id"] != repository
            || existing["head"]["ref"] != branch
            || existing["base"]["repo"]["id"] != repository
            || existing["base"]["ref"] != "main"
            || prior.len() != 1
        {
            return Err(INVALID_UPGRADE);
        }
        return Ok(());
    }
    let writer = access
        .template_writer(installation)
        .await
        .map_err(|_| "template_write_unavailable")?;
    let reference = format!("refs/heads/{branch}");
    let create = writer
        .request(Method::POST, &format!("{prefix}/git/refs"))
        .json(&json!({"ref":reference,"sha":sha_head}));
    let created =
        provider_response(create, StatusCode::CREATED, "template_branch_unconfirmed").await;
    let actual: Value = match created {
        Ok(response) => json_body(response).await?,
        Err(_) => {
            json(access.request(Method::GET, &format!("{prefix}/git/ref/heads/{branch}"))).await?
        }
    };
    if actual["ref"] != reference
        || actual["object"]["type"] != "commit"
        || actual["object"]["sha"] != sha_head
    {
        return Err(INVALID_UPGRADE);
    }
    let create = writer.request(Method::POST,&pulls).json(&json!({
        "base":"main","head":branch,
        "title":"chore(template): adopt the requested official template",
        "body":format!("Refs #{number}. The topic maintainer requested template `{revision}` in commit `{sha_head}`. This PR runs the same commit through the topic's maintenance checks.")
    }));
    let result: Value = json_body(
        provider_response(create, StatusCode::CREATED, "template_pull_unconfirmed").await?,
    )
    .await?;
    if result["head"]["sha"] != sha_head
        || result["head"]["repo"]["id"] != repository
        || result["base"]["repo"]["id"] != repository
        || result["base"]["sha"] != base
        || result["base"]["ref"] != "main"
        || result["head"]["ref"] != branch
    {
        return Err(INVALID_UPGRADE);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_refs_distinguish_fork_requests_and_bound_app_transfers() {
        let template = "a".repeat(40);
        let head = "c".repeat(40);
        let source = format!("chore/template-{template}");
        let copied = format!("{source}-pr-15-{head}");
        assert!(fork_request(&source));
        assert!(!fork_request(&copied));
        assert_eq!(
            parse(&copied),
            Some((template.as_str(), Some((15, head.as_str()))))
        );
        for invalid in [
            "chore/template-main".to_owned(),
            format!("{source}-pr-0-{head}"),
            format!("{source}-pr-015-{head}"),
            format!("{source}-pr-15-{}", "C".repeat(40)),
            format!("{source}-pr-15-{}", "0".repeat(64)),
            format!("{copied}/extra"),
        ] {
            assert!(parse(&invalid).is_none());
        }
        let mut user = PullAuthor {
            id: 1,
            login: Some("contributor".to_owned()),
        };
        assert!(!app_pull(&user, &copied));
        user.login = Some(format!("{}[bot]", github::repository_owner()));
        assert!(app_pull(&user, &copied));
        assert!(!app_pull(&user, &source));
    }

    #[tokio::test]
    async fn transfer_recovers_branch_and_binds_merge_to_live_owner_and_head() {
        use axum::{extract::Request, response::IntoResponse, Json, Router};
        use std::sync::{Arc, Mutex};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let github = crate::provisioning::tests::github_at(
            format!("http://{}/", listener.local_addr().unwrap())
                .parse()
                .unwrap(),
        );
        let base = "b".repeat(40);
        let head = "c".repeat(40);
        let branch = format!("{PREFIX}{}", "a".repeat(40));
        let copy = format!("{branch}-pr-2-{head}");
        let source = Arc::new(Mutex::new(json!({
            "id":200,"number":2,"state":"open","draft":false,
            "base":{"repo":{"id":42},"ref":"main","sha":base},
            "head":{"repo":{"id":44},"ref":branch,"sha":head},
            "user":{"id":234,"login":"contributor"}
        })));
        let relay = json!({
            "id":300,"number":3,"state":"open",
            "base":{"repo":{"id":42},"ref":"main","sha":base},
            "head":{"repo":{"id":42},"ref":copy,"sha":head},
            "user":{"id":8,"login":format!("{}[bot]",github::repository_owner())}
        });
        let writes = Arc::new(Mutex::new(Vec::new()));
        let service=Router::new().fallback({
            let source = source.clone();
            let relay = relay.clone();
            let writes = writes.clone();
            let copy = copy.clone();
            let head = head.clone();
            move |request:Request| {
                let source=source.clone();
                let relay=relay.clone();
                let writes = writes.clone();
                let copy = copy.clone();
                let head = head.clone();
                async move {
                    let (parts,body)=request.into_parts();
                    let path=parts.uri.path();
                    let bytes=axum::body::to_bytes(body,4096).await.unwrap();
                    let mut writes=writes.lock().unwrap();
                    let object=match (parts.method.as_str(),path) {
                        ("POST","/app/installations/20/access_tokens")=>{
                            let req:Value=serde_json::from_slice(&bytes).unwrap();
                            assert_eq!(req["repository_ids"],json!([42]));
                            if req["permissions"]["contents"]=="write" {
                                assert_eq!(req["permissions"],json!({"contents":"write","workflows":"write","pull_requests":"write"}));
                            }
                            return (StatusCode::CREATED,Json(json!({"token":"mock"}))).into_response();
                        },
                        ("GET","/repos/lean4human/test/pulls/2")=>source.lock().unwrap().clone(),
                        ("GET","/repos/lean4human/test/collaborators/contributor/permission")=>json!({"permission":"read","user":{"id":234}}),
                        ("GET","/repos/lean4human/test/pulls")=>{
                            if writes.len()>=2 {json!([relay])} else {json!([])}
                        },
                        ("POST","/repos/lean4human/test/git/refs")=>{
                            let req:Value=serde_json::from_slice(&bytes).unwrap();
                            assert_eq!(req,json!({"ref":format!("refs/heads/{copy}"),"sha":head}));
                            writes.push("ref");
                            // The ref was created, but the proxy lost the response.
                            return StatusCode::BAD_GATEWAY.into_response();
                        },
                        ("GET",path) if path==format!("/repos/lean4human/test/git/ref/heads/{copy}")=>
                            json!({"ref":format!("refs/heads/{copy}"),"object":{"type":"commit","sha":head}}),
                        ("POST","/repos/lean4human/test/pulls")=>{
                            let req:Value=serde_json::from_slice(&bytes).unwrap();
                            assert_eq!(req["head"],copy);
                            assert_eq!(req["base"],"main");
                            assert!(req["body"].as_str().unwrap().contains("#2"));
                            writes.push("pr");
                            return (StatusCode::CREATED,Json(relay)).into_response();
                        },
                        _ => panic!("unexpected {} {path}",parts.method),
                    };
                    Json(object).into_response()
                }
            }
        });
        let server = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
        let access = github.proof_access("20", 42).await.unwrap();
        let fork: PullRef = serde_json::from_value(source.lock().unwrap()["head"].clone()).unwrap();
        let slug = "lean4human/test";
        publish("20", &access, slug, 42, 2, &base, &fork)
            .await
            .unwrap();
        publish("20", &access, slug, 42, 2, &base, &fork)
            .await
            .unwrap();
        assert_eq!(*writes.lock().unwrap(), ["ref", "pr"]);
        let current: CanonicalPull = serde_json::from_value(relay).unwrap();
        let check = || check_transfer(&access, slug, 42, "234", &current);
        assert!(check().await.unwrap());
        assert_eq!(
            check_transfer(&access, slug, 42, "99", &current).await,
            Err(INVALID_UPGRADE)
        );
        source.lock().unwrap()["draft"] = json!(true);
        assert_eq!(check().await, Err(INVALID_UPGRADE));
        source.lock().unwrap()["draft"] = json!(false);
        source.lock().unwrap()["state"] = json!("closed");
        assert_eq!(check().await, Err(INVALID_UPGRADE));
        source.lock().unwrap()["state"] = json!("open");
        source.lock().unwrap()["head"]["sha"] = json!("d".repeat(40));
        assert_eq!(check().await, Err(INVALID_UPGRADE));
        server.abort();
        let _ = server.await;
    }
}
