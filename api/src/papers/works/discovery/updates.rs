//! Public catalog events are derived from visible source and decision rows on every request.
use super::*;
use crate::proofs;
use axum::response::{IntoResponse, Response};
use time::{
    format_description::well_known::{Rfc2822, Rfc3339},
    OffsetDateTime,
};
const INVALID: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_paper_update_query");

// Keep the receipt ID alongside the verdict. The problem history endpoint supplies
// subsequent proofs. Neither an accepted solution nor a notification picks the decision.
// verus-boundary 7c049204f71b3f62b00d3ca12996ddf06c7eb58c6558778fe4301c7175520041 Encode the frozen target equality and public decision projections with registered_proofs and verified_proofs.
pub(super) fn decision_lookup() -> Document {
    let mut variables = proofs::catalog_binding();
    variables.extend(doc! {"problem":"$problemId","decision":"$proofDecision"});
    let target = proofs::verified_proofs(doc! {"$expr":{"$and":proofs::receipt_equalities("$$")}});
    let current = proofs::registered_proofs(
        doc! {"$expr":{"$cond":[
        {"$eq":[{"$type":"$$decision"},"missing"]},
        {"$eq":[{"$type":"$problemId"},"missing"]},{"$eq":["$_id","$$decision"]}]}},
        "$$problem",
    );
    doc! {"$lookup":{"from":crate::store::PROOF_RECORDS,"localField":"repository.id","foreignField":"repositoryId",
    "let":variables,"pipeline":[{"$match":target},{"$match":current},{"$sort":{"_id":1}},{"$limit":1},
    {"$project":{"_id":0,"id":{"$toString":"$_id"},"verdict":1}}],"as":"decision"}}
}

struct Filter {
    search: Search,
    kinds: BTreeSet<String>,
    day: Option<String>,
}

impl Filter {
    // verus-boundary 3f729c9f19c5d2c87317e5649c354c24a05b6a54e318a82ce1ddf0af6c66ced2 Deserialize public event kinds, ISO calendar days and the shared discovery URL parameters.
    fn parse(raw: &str) -> Result<Self> {
        if raw.len() > 8192 {
            return Err(INVALID);
        }
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        let mut kinds = BTreeSet::new();
        let mut day = None;
        for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
            match key.as_ref() {
                "kind"
                    if matches!(
                        value.as_ref(),
                        "collected" | "problem" | "proved" | "disproved"
                    ) =>
                {
                    kinds.insert(value.into_owned());
                }
                "day"
                    if day.is_none()
                        && time::Date::parse(
                            &value,
                            &time::format_description::well_known::Iso8601::DEFAULT,
                        )
                        .is_ok_and(|d| d.to_string() == value) =>
                {
                    day = Some(value.into_owned())
                }
                "kind" | "day" | "cursor" | "locale" | "facet" | "facetCursor" | "facetQ" => {
                    return Err(INVALID)
                }
                _ => {
                    params.append_pair(&key, &value);
                }
            }
        }
        let search = Search::parse(&params.finish(), false).map_err(|_| INVALID)?;
        Ok(Self { search, kinds, day })
    }

    // verus-boundary ae0bbd6df068428c02596e80814dfc9057ab14ced59484c6681298f2bdebfc76 Decode date and kind choices for the verified event_visible rule.
    fn includes(&self, kind: &str, at: Option<&str>) -> bool {
        policy::event_visible(
            self.kinds.is_empty() || self.kinds.contains(kind),
            self.day.is_some(),
            at.is_some(),
            at.and_then(|t| t.get(..10)) == self.day.as_deref(),
        )
    }
}

#[derive(Default)]
struct Timeline(BTreeMap<String, Value>);

impl Timeline {
    // verus-boundary 0278d25acb383b668fbc2aacbf37ffe6816a1ef8e52109c2b4fc70594c26562f Format the receipt identity, UTC position and de-duplicated visible work links as a public event.
    fn add(
        &mut self,
        filter: &Filter,
        kind: &str,
        problem: Option<&Value>,
        work: &Value,
        at: Option<&str>,
    ) -> Result<()> {
        if !filter.includes(kind, at) {
            return Ok(());
        }
        let subject = problem.map_or(string(&work["id"]), |p| string(&p["problemId"]));
        let receipt = problem
            .and_then(|p| p["receiptId"].as_str())
            .filter(|_| matches!(kind, "proved" | "disproved"));
        let id = auth::sha256(&json!([kind, subject, receipt]).to_string());
        let millis = at
            .map(|value| {
                OffsetDateTime::parse(value, &Rfc3339)
                    .map(|t| t.unix_timestamp_nanos() / 1_000_000)
                    .map_err(|_| DATA)
            })
            .transpose()?;
        let position = format!(
            "{:020}-{id}",
            millis.map_or(0, |n| n - i64::MIN as i128 + 1)
        );
        let event=self.0.entry(position.clone()).or_insert_with(||{
            let mut event=json!({"id":id,"position":position,"kind":kind,"occurredAt":at,"works":[],
                "title":problem.map_or(&work["title"],|p|&p["title"])});
            if problem.is_some(){
                event["problemId"]=json!(subject);
                event["proofsUrl"]=json!(format!("/api/v1/problems/{subject}/proofs"));
            }
            if let Some(r)=receipt{event["receiptId"]=json!(r);}
            event
        });
        let works = event["works"].as_array_mut().ok_or(DATA)?;
        if !works.iter().any(|w| w["id"] == work["id"]) {
            works.push(work.clone());
        }
        Ok(())
    }

    // verus-boundary 10a1528516fce7ac399c692482f056eb81f2e84d220bcb8d9657cfab7e22a965 Map selected Paper source, publication and verified decision documents to public event DTOs.
    fn merge(&mut self, filter: &Filter, work: &Work) -> Result<()> {
        let Some(hit) = select(&filter.search, work, &mut Facets::default())? else {
            return Ok(());
        };
        let summary = work.summary();
        let link = json!({"id":work.id,"title":summary["title"],"sourceUrl":summary["sourceUrl"]});
        self.add(filter, "collected", None, &link, work.collected.as_deref())?;
        for p in hit.problems {
            self.add(
                filter,
                "problem",
                Some(&p.data),
                &link,
                p.data["publishedAt"].as_str(),
            )?;
            if let Some(at) = p.data["verifiedAt"].as_str() {
                self.add(
                    filter,
                    string(&p.data["status"]),
                    Some(&p.data),
                    &link,
                    Some(at),
                )?;
            }
        }
        Ok(())
    }

    // verus-boundary 32ac4eba6f4a59056346a21eaf8909539adeb8a4391c9fae2d891e209dcfb1e3 Decode the position cursor and apply retain_page to the ordered public events.
    fn page(self, cursor: Option<&str>) -> Result<Value> {
        if let Some(token) = cursor {
            let (time, hash) = token.split_once('-').ok_or(INVALID)?;
            if time.len() != 20
                || !time.bytes().all(|b| b.is_ascii_digit())
                || hash.len() != 43
                || !hash
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return Err(INVALID);
            }
        }
        let total = self.0.len();
        let mut events = self
            .0
            .into_iter()
            .rev()
            .filter(|(key, _)| cursor.is_none_or(|c| key.as_str() < c))
            .take(PAGE + 1)
            .map(|(_, event)| event)
            .collect::<Vec<_>>();
        let next = crate::pagination::retain_page(&mut events, PAGE)
            .map(|i| events[i]["position"].clone());
        Ok(json!({"events":events,"total":total,"nextCursor":next}))
    }
}

// verus-boundary b947d2196f375f060a31bfaea2ec15f6a60ff4bb354a86614944b6d5ef531688 Read public MongoDB evidence once and encode matching event pages for the requested filters.
pub(crate) async fn updates(
    app: &App,
    filters: &[String],
    locale: &str,
    cursor: Option<&str>,
) -> Result<Value> {
    let locale = LocaleQuery {
        locale: Some(locale.to_owned()),
    }
    .resolve()?;
    let filters = filters
        .iter()
        .map(|raw| Filter::parse(raw))
        .collect::<Result<Vec<_>>>()?;
    let mut timeline = Timeline::default();
    if !filters.is_empty() {
        let search = Search {
            locale,
            events: true,
            ..Search::default()
        };
        let mut candidates = Vec::new();
        let mut union = BTreeSet::new();
        let mut all = false;
        for filter in &filters {
            let ids = index::keys(app, &filter.search).await?;
            if let Some(ids) = &ids {
                union.extend(ids.iter().cloned())
            } else if filter.search.has("workId") {
                union.insert(filter.search.get("workId").to_owned());
            } else {
                all = true
            }
            candidates.push(ids);
        }
        let keys = (!all).then(|| union.into_iter().collect::<Vec<_>>());
        for work in catalog::load(app, &search, None, keys.as_deref()).await? {
            for (filter, ids) in filters.iter().zip(&candidates) {
                if ids
                    .as_ref()
                    .is_none_or(|ids| ids.binary_search(&work.id).is_ok())
                {
                    timeline.merge(filter, &work)?;
                }
            }
        }
    }
    timeline.page(cursor)
}

// verus-boundary d3046a6a73ec7ccdfa1bfb2478531565bf24311b21d82cbcddddc0b9890f7276 Decode locale, cursor and public filter query pairs using form_urlencoded.
fn public_query(raw: &str) -> Result<(String, &'static str, Option<String>)> {
    if raw.len() > 8192 {
        return Err(INVALID);
    }
    let mut locale = None;
    let mut cursor = None;
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
        match key.as_ref() {
            "locale" if locale.is_none() => locale = Some(value.into_owned()),
            "cursor" if cursor.is_none() => cursor = Some(value.into_owned()),
            "locale" | "cursor" => return Err(INVALID),
            _ => {
                params.append_pair(&key, &value);
            }
        }
    }
    let locale = LocaleQuery { locale }.resolve()?;
    Ok((params.finish(), locale, cursor))
}

// verus-boundary 79c070a1d777266fcea9960f2eeeaac401ec07d39d6eddc9d6f61919a6e8ba09 Forward the decoded public filter and cursor to the common timeline reader.
async fn public_page(app: &App, raw: &str) -> Result<(Value, &'static str)> {
    let (filter, locale, cursor) = public_query(raw)?;
    Ok((
        updates(app, &[filter], locale, cursor.as_deref()).await?,
        locale,
    ))
}

// verus-boundary 0191b5014c00979ea8592827570ecc3790c3a152f334f9bc4865c2d35bea54cd Escape XML text and attributes and remove characters excluded by XML 1.0.
fn xml(value: &str) -> String {
    value.chars().filter(|c|matches!(*c,'\t'|'\r'|'\n'|' '..='\u{d7ff}'|'\u{e000}'..='\u{fffd}'|'\u{10000}'..='\u{10ffff}'))
        .collect::<String>().replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;")
        .replace('"',"&quot;").replace('\'',"&apos;")
}

// verus-boundary 62e0d6073ca5dd6df7133aae6f837999e661173c9be88cd93463eb93f2cae505 Encode dated public events into RSS 2.0 or Atom with site-owned links and UTC timestamps.
fn document(page: &Value, locale: &str, origin: &str, atom: bool, raw: &str) -> Result<String> {
    let events = array(&page["events"]);
    let base = xml(&format!("{origin}/{locale}"));
    let home = format!("{base}/papers");
    let heading = if locale == "zh" {
        "Paper 研究动态"
    } else {
        "Paper updates"
    };
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    if atom {
        let mut feed = format!("{origin}/api/v1/paper-discovery/updates.atom");
        if !raw.is_empty() {
            feed.push('?');
            feed.push_str(raw);
        }
        let feed = xml(&feed);
        // Atom requires a feed timestamp even on an empty page. This is feed
        // generation time, never presented as a publication or receipt time.
        let updated = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| DATA)?;
        out.push_str(&format!(r#"<feed xmlns="http://www.w3.org/2005/Atom"><id>{feed}</id><title>{heading}</title><author><name>Lean4Human</name></author><link rel="self" href="{feed}"/><link href="{home}"/><updated>{updated}</updated>"#));
    } else {
        out.push_str(&format!(r#"<rss version="2.0"><channel><title>{heading}</title><link>{home}</link><description>{heading}</description>"#));
    }
    for event in events {
        let Some(at) = event["occurredAt"].as_str() else {
            continue;
        };
        let id = string(&event["id"]);
        let title = xml(&format!(
            "[{}] {}",
            string(&event["kind"]),
            string(&event["title"])
        ));
        let link = if let Some(problem) = event["problemId"].as_str() {
            format!("{base}/problems/{}", xml(problem))
        } else {
            format!(
                "{base}/papers/works/{}",
                xml(string(&event["works"][0]["id"]))
            )
        };
        if atom {
            out.push_str(&format!(r#"<entry><id>urn:lean4human:paper:{id}</id><title>{title}</title><link href="{link}"/><updated>{at}</updated></entry>"#));
        } else {
            let date = OffsetDateTime::parse(at, &Rfc3339)
                .map_err(|_| DATA)?
                .format(&Rfc2822)
                .map_err(|_| DATA)?;
            out.push_str(&format!(r#"<item><guid isPermaLink="false">urn:lean4human:paper:{id}</guid><title>{title}</title><link>{link}</link><pubDate>{date}</pubDate></item>"#));
        }
    }
    out.push_str(if atom { "</feed>" } else { "</channel></rss>" });
    Ok(out)
}

// verus-boundary cdfcc116b7cde99f03c2862f53bfba03d810410533ae5d64bf52fb77103cb2b6 Render the current public event page with the selected XML content type and no-store headers.
async fn feed(app: &App, raw: &str, atom: bool) -> Result<Response> {
    let (page, locale) = public_page(app, raw).await?;
    let origin = app
        .browser
        .as_ref()
        .map_or("https://lean4human.org", |b| b.public_origin());
    let body = document(&page, locale, origin, atom, raw)?;
    let mime = if atom {
        "application/atom+xml; charset=utf-8"
    } else {
        "application/rss+xml; charset=utf-8"
    };
    Ok((
        [("content-type", mime), ("cache-control", "no-store")],
        body,
    )
        .into_response())
}

#[utoipa::path(get,path="/api/v1/paper-discovery/updates",operation_id="listPaperUpdates",
params(("locale"=Option<String>,Query),("cursor"=Option<String>,Query),("day"=Option<String>,Query,description="UTC calendar day"),("kind"=Option<String>,Query,description="collected, problem, proved or disproved"),("category"=Option<String>,Query),("workId"=Option<String>,Query),("authorId"=Option<String>,Query)),
responses((status=200,description="Deduplicated public Paper events, total and nextCursor. Accepts public discovery filters. Missing times are null and excluded from daily results."),(status=400,description="Unknown or invalid public filter.")))]
// verus-boundary 70604a6805d25e458bd8f9c46c36de854893b57eccd485bed7c25a83fd3d0bcd Map the Axum public event query to a non-cacheable JSON response.
pub(in crate::papers) async fn list(
    State(app): State<App>,
    RawQuery(raw): RawQuery,
) -> Result<Response> {
    let (page, _) = public_page(&app, raw.as_deref().unwrap_or_default()).await?;
    Ok(([("cache-control", "no-store")], Json(page)).into_response())
}

#[utoipa::path(get,path="/api/v1/paper-discovery/updates.rss",operation_id="paperUpdatesRss",
params(("locale"=Option<String>,Query),("day"=Option<String>,Query),("kind"=Option<String>,Query),("category"=Option<String>,Query)),
responses((status=200,description="Dated public Paper events using the same public discovery filters.",body=String,content_type="application/rss+xml"),(status=400,description="Invalid public filter.")))]
// verus-boundary 4ef67717622d98ed0dc4b17496f424aa35514fcf16e4e010ceac4af90b05bc2e Map the Axum public query to an RSS response.
pub(in crate::papers) async fn rss(
    State(app): State<App>,
    RawQuery(raw): RawQuery,
) -> Result<Response> {
    feed(&app, raw.as_deref().unwrap_or_default(), false).await
}

#[utoipa::path(get,path="/api/v1/paper-discovery/updates.atom",operation_id="paperUpdatesAtom",
params(("locale"=Option<String>,Query),("day"=Option<String>,Query),("kind"=Option<String>,Query),("category"=Option<String>,Query)),
responses((status=200,description="Dated public Paper events using the same public discovery filters.",body=String,content_type="application/atom+xml"),(status=400,description="Invalid public filter.")))]
// verus-boundary 15cde6812d0d63609af29a6001497c409954f06d382ec739f6b1392efee3516c Map the Axum public query to an Atom response.
pub(in crate::papers) async fn atom(
    State(app): State<App>,
    RawQuery(raw): RawQuery,
) -> Result<Response> {
    feed(&app, raw.as_deref().unwrap_or_default(), true).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_disproofs_deduplicate_sources_and_exclude_unknown_times() {
        let day = Filter::parse("kind=disproved&day=2026-12-15").unwrap();
        let receipt = json!({"problemId":"p","receiptId":"r","title":"Example"});
        let mut timeline = Timeline::default();
        for n in [1, 2, 1] {
            let work = json!({"id":n.to_string()});
            for at in [
                Some("2026-12-15T23:59:59Z"),
                None,
                Some("2026-12-16T00:00:00Z"),
            ] {
                timeline
                    .add(&day, "disproved", Some(&receipt), &work, at)
                    .unwrap();
            }
        }
        let page = timeline.page(None).unwrap();
        assert_eq!(page["total"], 1);
        assert_eq!(page["events"][0]["works"].as_array().unwrap().len(), 2);
        assert_eq!(page["events"][0]["kind"], "disproved");
        assert_eq!(page["events"][0]["occurredAt"], "2026-12-15T23:59:59Z");
    }

    #[test]
    fn cursor_continues_after_the_anchor_is_withdrawn() {
        let filter = Filter::parse("").unwrap();
        let mut timeline = Timeline::default();
        for index in 0..23 {
            let at = (index != 0).then_some("2026-12-15T12:00:00Z");
            timeline
                .add(
                    &filter,
                    "collected",
                    None,
                    &json!({"id":index.to_string(),"title":"Report"}),
                    at,
                )
                .unwrap();
        }
        let first = Timeline(timeline.0.clone()).page(None).unwrap();
        let cursor = first["nextCursor"].as_str().unwrap();
        assert_eq!(first["events"][19]["position"], cursor);
        timeline.0.remove(cursor);
        let last = timeline.page(Some(cursor)).unwrap();
        assert_eq!(last["events"].as_array().unwrap().len(), 3);
        assert!(last["events"][2]["occurredAt"].is_null());
        assert!(last["nextCursor"].is_null());
        assert!(!document(&last, "en", "https://example.org", true, "")
            .unwrap()
            .contains(string(&last["events"][2]["id"])));
    }
}
