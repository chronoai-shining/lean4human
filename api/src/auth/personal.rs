use super::*;

// verus-boundary b854da713cac3ad62de1cf2e7572afa22e28399ab7d9d9319bef554c83571da1 Normalizes the NyxID key JSON and parsed endpoint origin into the eighteen facts consumed by personal_connection.
fn personal_connection(row: &Value, id: &str, slug: &str, origin: &str) -> bool {
    policy::personal_connection(policy::PersonalConnection {
        identity: row["id"] == id,
        slug: row["slug"] == slug,
        personal: row["credential_source"]["type"] == "personal",
        active: row["is_active"] == true,
        custom: row["source"] == "custom",
        catalog_id: !row["catalog_service_id"].is_null(),
        catalog_slug: !row["catalog_service_slug"].is_null(),
        node_id: !row["node_id"].is_null(),
        node_binding: row["has_node_binding"] != false,
        endpoint: row["endpoint_url"]
            .as_str()
            .and_then(|s| endpoint(s, false).ok())
            .is_some_and(|u| u.path() == "/" && u.origin().ascii_serialization() == origin),
        jwt: matches!(
            row["identity_propagation_mode"].as_str(),
            Some("jwt" | "both")
        ),
        audience: row["identity_jwt_audience"] == origin,
        delegates: row["inject_delegation_token"] == true,
        scope: row["delegation_token_scope"] == "account:read",
        forward_disabled: row["forward_access_token"] == false,
        no_auth: row["auth_method"] == "none",
        no_credential: row["credential_type"] == "none",
        no_api_key: row["api_key_id"].is_null(),
    })
}

// verus-boundary 1fe1d04c1e709ce74ab3fa88bc17eedd30b6e7df32d6dbdbe55b31e073614179 Project the verified assertion without exposing the private personal profile.
pub(crate) async fn account_assertion(a: &App, h: &HeaderMap) -> Result<Value> {
    Ok(account_connection(a, h).await?.0)
}

// verus-boundary c3a3784eb78a5048bfea7f82db06646e235eca787cfee15b5283a2349107c00c Verify the assertion and return the checked profile only for a personal service bound to this portal.
pub(super) async fn account_connection(
    a: &App,
    h: &HeaderMap,
) -> Result<(Value, Option<(Value, u64)>)> {
    let browser = a.browser.as_ref();
    let (assertion, personal) = a
        .identity
        .verify_connection(&a.http, h, browser.map(|b| b.origin.as_str()))
        .await?;
    if !personal {
        return Ok((assertion, None));
    }
    if h.contains_key("authorization") || assertion["sa"] == true {
        return Err(BAD);
    }
    let delegation = valid_token(one(h, DELEGATION_HEADER)?.ok_or(BAD)?)?;
    let browser = browser.ok_or(BAD)?;
    let provider = browser.provider(&a.http).await?;
    if !policy::grant_provider(
        a.org_base.origin() == provider.token_endpoint.origin(),
        provider.issuer == assertion["iss"],
    ) {
        return Err(ORG_DOWN);
    }
    let token = browser
        .keys
        .claims(
            &a.http,
            &provider.jwks_uri,
            &provider.issuer,
            &[&provider.issuer],
            delegation,
            false,
        )
        .await?;
    let issued = token["iat"].as_u64().ok_or(BAD)?;
    let expires = token["exp"].as_u64().ok_or(BAD)?;
    let time = now();
    let delegation_matches = policy::delegation(
        token["sub"] == assertion["sub"],
        token["token_type"] == "access",
        token["delegated"] == true,
        token["scope"] == "account:read",
        token["delegation_origin"] == "service",
        Some(expires),
        time,
    );
    if !policy::personal_token(
        token["aud"] == provider.issuer,
        token["sa"] == true,
        delegation_matches,
        policy::personal_token_time(issued, expires, time),
    ) {
        return Err(BAD);
    }
    let slug = token["act"]["sub"]
        .as_str()
        .filter(|s| identity::ident(s))
        .ok_or(BAD)?;
    let id = assertion["nyx_service_id"].as_str().ok_or(BAD)?;
    let key = read_org(a, &format!("/api/v1/keys/{id}"), delegation, true).await?;
    if !personal_connection(&key, id, slug, &browser.origin) {
        return Err(DENIED);
    }
    let profile = read_org(a, "/api/v1/users/me", delegation, true).await?;
    if !policy::delegated_profile(
        profile["id"] == assertion["sub"],
        profile["is_active"] == true,
    ) || profile["user_type"] != "person"
    {
        return Err(DENIED);
    }
    let checked_at = now();
    if !policy::unexpired(assertion["exp"].as_u64().ok_or(BAD)?, checked_at)
        || !policy::unexpired(expires, checked_at)
    {
        return Err(BAD);
    }
    Ok((assertion, Some((profile, expires))))
}
