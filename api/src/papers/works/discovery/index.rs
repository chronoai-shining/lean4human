//! Only the extension's preparation job builds indexes. A missing or incompatible
//! text index must fail the read, even if another collection supplied a match.
use super::*;

pub(super) const UNAVAILABLE: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "paper_search_index_unavailable",
);
const REFERENCE: &str = "paper_reference_text_v1";
const SOURCE: &str = "paper_source_text_v1";
const LANGUAGE: &str = "_paperSearchLanguage";
const FIELDS: [(&str, &str, &[&str]); 2] = [
    (
        "proofProblems",
        REFERENCE,
        &[
            "references.citation",
            "references.translations.en.citation",
            "references.translations.zh.citation",
            "workSources.url",
            "workSources.citationKey",
        ],
    ),
    (
        "papers",
        SOURCE,
        &[
            "workSource.title",
            "workSource.url",
            "workSource.citationKey",
            "sourceUrl",
        ],
    ),
];

// verus-boundary 7d3584181fc2567b1919cadbdf155b7a1a748115a751b4a973e179c9501de1f2 Install only the Paper search text definitions on the fields already maintained by publication writers.
pub(crate) async fn prepare_search(app: &App) -> Result<()> {
    work_sources::prepare(app).await?;
    for (name, index, paths) in FIELDS {
        let keys: Document = paths
            .iter()
            .map(|k| ((*k).to_owned(), Bson::String("text".into())))
            .collect();
        let options = mongodb::options::IndexOptions::builder()
            .name(index.to_owned())
            .default_language("none".to_owned())
            .language_override(LANGUAGE.to_owned())
            .build();
        app.store
            .durable_collection(name)
            .create_index(IndexModel::builder().keys(keys).options(options).build())
            .await
            .map_err(|_| UNAVAILABLE)?;
    }
    supplements::prepare_search(app).await
}

// MongoDB's Unicode tokenizer keeps connector underscores inside a term.
// verus-boundary cb8a712ef4d7ba5a7fdcfd8da4c5d8af5dc0400a4919272d2f712d3fafeac600 Decode a searchable word character shared by the MongoDB anchor and the final phrase check.
fn word_character(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

// A single positive word is a superset for a contiguous phrase. Never pass
// user punctuation, quotes or negation to MongoDB's query language.
// verus-boundary 8504d6efab3c3923902c61520d3f236c405d658697815cebdb1f3af70144170c Extract an alphanumeric term from a normalized query without MongoDB text operators.
pub(super) fn anchor(text: &str) -> Option<&str> {
    text.split(|c| !word_character(c))
        .filter(|v| v.chars().any(char::is_alphanumeric))
        .max_by_key(|w| w.len())
}

// verus-boundary bcb3fa7a7e9edd3ab3645bf45949cb13ca17a46c652911f8a1fd1e1a96cb1a49 Check literal normalized phrase boundaries using the verified whole_word predicate.
pub(super) fn phrase(raw: &str, needle: &str) -> bool {
    let value = folded(raw);
    value.match_indices(needle).any(|(offset, _)| {
        policy::whole_word(
            value[..offset]
                .chars()
                .next_back()
                .is_some_and(word_character),
            value[offset + needle.len()..]
                .chars()
                .next()
                .is_some_and(word_character),
        )
    })
}

// MongoDB permits only one text index on a collection. A differently scoped
// one would still answer $text, but could silently omit a whole source field.
// verus-boundary ac0fa2c1b000d86ab90292795baeeeffcac0d35b0e10ae0c824a5b7ecc36ae1f Verify the live text index definition, language and source-key lookup before using the MongoDB reader.
async fn required(app: &App, text: bool) -> Result<()> {
    for (name, index, paths) in FIELDS {
        let key = if name == "papers" {
            "workSource.id"
        } else {
            "workSources.id"
        };
        let mut lookup = false;
        let mut words = !text;
        let mut indexes = app
            .store
            .durable_collection(name)
            .list_indexes()
            .await
            .map_err(|_| UNAVAILABLE)?;
        while let Some(model) = indexes.try_next().await.map_err(|_| UNAVAILABLE)? {
            let opts = model.options.unwrap_or_default();
            if opts.hidden == Some(true) || opts.partial_filter_expression.is_some() {
                continue;
            }
            lookup |= model.keys == doc! {key:1};
            words |= opts.name.as_deref() == Some(index)
                && model.keys == doc! {"_fts":"text","_ftsx":1}
                && opts.default_language.as_deref() == Some("none")
                && opts.language_override.as_deref() == Some(LANGUAGE)
                && opts
                    .weights
                    .is_some_and(|weights| paths.iter().all(|field| weights.contains_key(*field)));
        }
        if !lookup || !words {
            return Err(UNAVAILABLE);
        }
    }
    Ok(())
}

// verus-boundary f8569552b8cd40abe5ba4ed311a8e5fe100ecf53a9f79f53c049b79b8b98133f Read only work coordinates from the two native text indexes, keeping provisional references scoped to their problem.
async fn original(app: &App, term: &str) -> Result<BTreeSet<String>> {
    let word = anchor(term).ok_or(UNAVAILABLE)?;
    let mut ids = BTreeSet::new();
    for (name, _, _) in FIELDS {
        let projection = if name == "papers" {
            doc! {"_id":0,"workSource.id":1}
        } else {
            doc! {"_id":0,"workSources.id":1,"workSources.confirmed":1,"problemId":1}
        };
        let mut cursor = app
            .store
            .durable_collection(name)
            .find(doc! {"$text":{"$search":word,"$language":"none"}})
            .projection(projection)
            .max_time(Duration::from_secs(15))
            .await
            .map_err(|_| UNAVAILABLE)?;
        while let Some(row) = cursor.try_next().await.map_err(|_| UNAVAILABLE)? {
            if name == "papers" {
                if let Ok(id) = row.get_document("workSource").and_then(|v| v.get_str("id")) {
                    ids.insert(id.to_owned());
                }
            } else if let Ok(sources) = row.get_array("workSources") {
                for source in sources.iter().filter_map(Bson::as_document) {
                    let id = text_field(source, "id")?;
                    if source.get_bool("confirmed").unwrap_or(false) {
                        ids.insert(id.to_owned());
                    } else if let Ok(problem) = row.get_str("problemId") {
                        ids.insert(format!("{id}.{problem}"));
                    }
                }
            }
        }
    }
    Ok(ids)
}

// None is reserved for a genuinely non-text request. An empty intersection
// must stay empty, including in feeds that mix text and non-text follows.
// verus-boundary 27471c36795c6e979b2f7f5c121d9eceb0e57b56d23bbac78402248595576333 Resolve each search field against its index and intersect candidate work keys before live authorization.
pub(super) async fn keys(app: &App, s: &Search) -> Result<Option<Vec<String>>> {
    if !s.text_search() {
        return Ok(None);
    }
    required(app, s.has("q") || s.has("title")).await?;
    let mut all: Option<BTreeSet<String>> = None;
    for field in ["q", "title", "author", "abstract", "authorId"] {
        for value in s.values(field) {
            let term = if field != "q" {
                value.as_str()
            } else if s.identity.is_some() {
                s.identifier_text()
            } else {
                &s.needle
            };
            let mut ids = if matches!(field, "q" | "title") {
                original(app, term).await?
            } else {
                BTreeSet::new()
            };
            if let Some(key) = s.identity.as_ref().filter(|_| field == "q") {
                ids.insert(key.clone());
                if let Some(id) = term
                    .strip_prefix("10.48550/arxiv.")
                    .and_then(work_sources::search_key)
                {
                    ids.insert(id);
                }
                ids.extend(supplements::identifier_candidates(app, term).await?);
            } else {
                ids.extend(supplements::text_candidates(app, field, term).await?);
            }
            if let Some(prior) = &mut all {
                prior.retain(|key| ids.contains(key))
            } else {
                all = Some(ids)
            }
        }
    }
    Ok(Some(all.ok_or(UNAVAILABLE)?.into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn independent_text_paths_index_parallel_arrays_and_new_writes() {
        use crate::auth::tests::{defaults, mongo_fixture};
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let coll = app.store.durable_collection("proofProblems");
        let mut row = doc! {"problemId":"L4H-20261211-145831-AE70-Multiple",
        "references":[{"role":"open-as-of","url":"https://doi.org/10.1234/first","citation":"Geometry 120",
         "translations":{"zh":{"citation":"代数几何"}}},
        {"role":"open-as-of","url":"https://doi.org/10.1234/second","citation":"SEE DOI:10.1234/Other"}]};
        work_sources::write_problem_sources(&mut row);
        coll.insert_one(row.clone()).await.unwrap();
        prepare_search(&app).await.unwrap();
        row.insert("problemId", "L4H-20261211-145831-AE71-Multiple");
        coll.insert_one(row).await.unwrap();
        for term in ["geometry", "代数几何", "other", "second"] {
            assert_eq!(
                coll.count_documents(doc! {"$text":{"$search":term}})
                    .await
                    .unwrap(),
                2,
                "{term}"
            );
        }
        let papers = app.store.durable_collection("papers");
        for (i, title) in [
            "Paper_Alpha",
            "Beta-note",
            "代数，拓扑",
            "Café",
            "Γάμμα",
            "Euler's notes",
        ]
        .into_iter()
        .enumerate()
        {
            papers
                .insert_one(doc! {"workSource":{"title":title,"id":i.to_string()}})
                .await
                .unwrap();
        }
        assert!(!phrase("Paper_Alpha", "alpha"));
        let mut missing = Vec::new();
        for (i, term) in ["paper_alpha", "beta", "拓扑", "café", "γάμμα", "euler"]
            .into_iter()
            .enumerate()
        {
            let ids = original(&app, term).await.unwrap();
            if !ids.contains(&i.to_string()) {
                missing.push(term);
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
        papers.drop_index(SOURCE).await.unwrap();
        papers
            .create_index(
                IndexModel::builder()
                    .keys(doc! {"workSource.title":"text"})
                    .options(
                        mongodb::options::IndexOptions::builder()
                            .name(SOURCE.to_owned())
                            .default_language("none".to_owned())
                            .language_override(LANGUAGE.to_owned())
                            .build(),
                    )
                    .build(),
            )
            .await
            .unwrap();
        assert_eq!(required(&app, true).await.unwrap_err().1, UNAVAILABLE.1);
        db.drop().await.unwrap();
    }
}
