use super::{store, ApiError, CatalogOverview, Result, INVALID_RECORD};
use crate::snapshots::WINDOW_MS;
use mongodb::{
    bson::{self, doc, oid::ObjectId, DateTime, Document},
    options::ReturnDocument,
    Collection,
};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use summer::tracing;
use tokio::time::Instant;

const OVERVIEW: &str = "overview";
const LEASE_MS: i64 = 30_000;

#[derive(Clone)]
pub(crate) struct LedgerView {
    store: Arc<store::Store>,
    views: Collection<Document>,
    pub(crate) feed: crate::live::Feed,
}

enum Claim {
    Acquired(ObjectId),
    Wait(Duration),
}

/// The MongoDB publication is also the Redis wire payload. Legacy rows have
/// one committed publication per window and start at sequence zero.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Publication {
    published_window: i64,
    #[serde(default)]
    publication_sequence: i64,
    published: CatalogOverview,
}

impl Publication {
    // verus-boundary c8f728d97593bf44acc9301b3b0d5ef8f500a7193e2bb423624b81b9d7245f33 Decode the publication order through ledger_version and publish the validated counts to the local watch feed.
    fn observe(&self, feed: &crate::live::Feed, expected_window: i64) -> Result<()> {
        let sequence = self.publication_sequence;
        let version =
            crate::catalog_policy::portal::ledger_version(self.published_window, sequence)
                .ok_or(INVALID_RECORD)?;
        let expected = crate::catalog_policy::portal::ledger_version(expected_window, sequence)
            .ok_or(INVALID_RECORD)?;
        let view = &self.published;
        if !crate::catalog_policy::overview_totals_consistent(
            view.total_problems,
            view.unproved_problems,
            view.proved_problems,
            view.disproved_problems,
        ) || !crate::catalog_policy::portal::ledger_discoverers(
            view.inscribed_discoverers,
            view.total_problems,
        ) {
            return Err(INVALID_RECORD);
        }
        feed.observe(version, expected, view);
        Ok(())
    }
}

// verus-boundary de2200b050130b1cf7568bf15144a4b48d7645a361d26c41058c9b477731b4a6 Convert the BSON clock through the verified window_delay into a Tokio scheduling duration.
fn until_boundary(at: DateTime) -> Duration {
    Duration::from_millis(crate::catalog_policy::portal::window_delay(
        at.timestamp_millis(),
    ))
}

impl LedgerView {
    // verus-boundary d8fe8de3622114bd9edc8c9ba7aacce055827ab400b0a7d34218edf15a2d933c Bind the catalog snapshot MongoDB collection and its live publication sender.
    pub(crate) fn new(store: Arc<store::Store>) -> Self {
        let views = store.durable_collection("catalogSnapshots");
        Self {
            store,
            views,
            feed: Default::default(),
        }
    }

    // verus-boundary a0e1a02db1c48df212f1e0a3a071f70a50841a314d362ac583f8e07d93456596 Decode the currently published overview from its MongoDB document.
    pub(crate) async fn read(&self) -> Result<CatalogOverview> {
        #[derive(Deserialize)]
        struct Published {
            published: Option<CatalogOverview>,
        }

        self.views
            .clone_with_type::<Published>()
            .find_one(doc! {"_id": OVERVIEW})
            .projection(doc! {"_id": 0, "published": 1})
            .await?
            .and_then(|view| view.published)
            .ok_or(INVALID_RECORD)
    }

    // verus-boundary e3d32010ee7fc5be426ddd733579185c9524c91d2a16c422cbd9671c76fb1cb7 Execute the atomic MongoDB lease update, observe its snapshot and apply ledger_waits_for_boundary to the returned terms.
    async fn claim(&self, at: DateTime, window: i64, changed: bool) -> Result<Claim> {
        let owner = ObjectId::new();
        // Match by the unique _id even when another writer wins the first upsert.
        // The conditional update preserves the currently published result.
        let window_operator = if changed { "$lte" } else { "$lt" };
        let eligible = doc! {"$and": [
            {window_operator: [{"$ifNull": ["$publishedWindow", null]}, window]},
            {"$lte": [{"$ifNull": ["$claimWindow", null]}, window]},
            {"$lte": [{"$ifNull": ["$leaseUntil", null]}, "$$NOW"]}
        ]};
        let lease = doc! {"owner": owner, "claimWindow": window, "leaseUntil": {"$add": ["$$NOW", LEASE_MS]}};
        let row = self
            .views
            .find_one_and_update(
                doc! {"_id": OVERVIEW},
                vec![doc! {"$replaceWith": {"$cond": [eligible,
                    {"$mergeObjects": ["$$ROOT", lease]},
                    "$$ROOT"
                ]}}],
            )
            .projection(doc! {"owner": 1, "claimWindow": 1, "publishedWindow": 1, "publicationSequence": 1, "published": 1})
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await?
            .ok_or(INVALID_RECORD)?;
        // All replicas already inspect this row while claiming a window. A
        // follower observes the winner here, including on a standalone MongoDB.
        if !changed && row.contains_key("published") {
            let snapshot: Publication =
                bson::deserialize_from_document(row.clone()).map_err(|_| INVALID_RECORD)?;
            snapshot.observe(&self.feed, window)?;
        }
        if row.get_object_id("owner").ok() == Some(owner) {
            return Ok(Claim::Acquired(owner));
        }
        let boundary = until_boundary(at);
        if crate::catalog_policy::portal::ledger_waits_for_boundary(
            row.get_i64("publishedWindow").ok(),
            row.get_i64("claimWindow").ok(),
            window,
        ) {
            return Ok(Claim::Wait(boundary));
        }
        Ok(Claim::Wait(
            boundary.min(Duration::from_millis(LEASE_MS as u64)),
        ))
    }

    // verus-boundary 5275b2ffbeb50e89cef3b6e02ce098c0be14794e942b5755fa3a75ab63eab5d0 Publish BSON under the owner and lease filter and notify live readers on a matched write.
    async fn publish(
        &self,
        owner: ObjectId,
        window: i64,
        snapshot: &CatalogOverview,
    ) -> Result<Option<Publication>> {
        let published = bson::serialize_to_document(snapshot).map_err(|_| INVALID_RECORD)?;
        let result = self.views.clone_with_type::<Publication>().find_one_and_update(
            doc! {"_id": OVERVIEW, "owner": owner, "claimWindow": window, "$expr": {"$gt": ["$leaseUntil", "$$NOW"]}},
            doc! {"$set": {"published": published, "publishedWindow": window},
                  "$inc": {"publicationSequence": 1_i64},
                  "$unset": {"owner": "", "leaseUntil": "", "claimWindow": ""}},
        ).return_document(ReturnDocument::After).await?;
        Ok(result)
    }

    // verus-boundary c4837a2bbc67356aa648a6e53fbb2a1f6678d69abc95a8f1fee9b8ca8b5e025f Time-bound the authoritative catalog read and publish the complete result under the MongoDB lease.
    async fn compute(
        &self,
        owner: ObjectId,
        window: i64,
        at: DateTime,
    ) -> Result<Option<Publication>> {
        let updated_at = at.try_to_rfc3339_string().map_err(|_| INVALID_RECORD)?;
        let snapshot = tokio::time::timeout(
            super::MAX_TIME,
            super::catalog_overview(&self.store, updated_at),
        )
        .await
        .map_err(|_| INVALID_RECORD)??;
        let published = self.publish(owner, window, &snapshot).await?;
        if published.is_some() {
            tracing::info!(event = "catalog_overview_published", window,
                updated_at = %snapshot.updated_at, total_problems = snapshot.total_problems);
        }
        Ok(published)
    }

    // verus-boundary 21ae6db47b603f1529a2ca70cf505e80016fa5eac2666069536b065ae0338704 Force the Redis ticket holder's refresh under MongoDB ownership and encode the confirmed publication.
    pub(crate) async fn build_shared(&self) -> Result<Vec<u8>> {
        let at = DateTime::now();
        let window = at.timestamp_millis().div_euclid(WINDOW_MS);
        let Claim::Acquired(owner) = self.claim(at, window, true).await? else {
            return Err(INVALID_RECORD);
        };
        let publication = self
            .compute(owner, window, at)
            .await?
            .ok_or(INVALID_RECORD)?;
        serde_json::to_vec(&publication).map_err(|_| INVALID_RECORD)
    }

    // verus-boundary 43948eb167a3b1d21c1e0d451664b674bfe60e603c9546a592d46a826cc722c8 Decode the shared MongoDB publication, validate counts and advance the local feed in publication order.
    pub(crate) fn apply_shared(&self, bytes: &[u8]) -> Result<()> {
        let publication: Publication = serde_json::from_slice(bytes).map_err(|_| INVALID_RECORD)?;
        publication.observe(&self.feed, publication.published_window)
    }

    // verus-boundary 49d413141ba130810355d3837f544a89fed23392816308b9071c743e19635474 Acquire the MongoDB lease, run the catalog read with a timeout and publish the resulting snapshot.
    pub(crate) async fn refresh(&self, at: DateTime) -> Result<Duration> {
        self.refresh_triggered(at, "unknown").await
    }

    // verus-boundary 7eaa5812d87dcd4a995cc10ef5137bc727291b07595ae2f544abb922ed9fc3d1 Times only the elected ledger writer and propagates the original refresh result.
    async fn refresh_triggered(&self, at: DateTime, trigger: &'static str) -> Result<Duration> {
        let start = Instant::now();
        let window = at.timestamp_millis().div_euclid(WINDOW_MS);
        let owner = match self.claim(at, window, false).await? {
            Claim::Acquired(owner) => owner,
            Claim::Wait(delay) => return Ok(delay.saturating_sub(start.elapsed())),
        };
        let mut job = crate::telemetry::job("ledger", trigger);
        let result = self
            .compute(owner, window, at)
            .await
            .and_then(|publication| {
                publication
                    .map(|value| value.observe(&self.feed, window))
                    .transpose()
            });
        job.finish(matches!(result, Ok(Some(_))));
        if result?.is_none() {
            return Ok(Duration::ZERO);
        }
        Ok(until_boundary(at).saturating_sub(start.elapsed()))
    }

    // verus-boundary 55b24c6eefe14fb005d744bf1ee54f07f8d2c935c491f9ab28ca24be4877c66e Schedule refreshes using the wall clock and propagate failures to the live feed.
    pub(crate) async fn run(&self) {
        loop {
            let at = DateTime::now();
            let delay = match self.refresh_triggered(at, "periodic").await {
                Ok(delay) => delay,
                Err(ApiError(_, code)) => {
                    self.feed.failed();
                    tracing::warn!(event = "catalog_overview_refresh_failed", code);
                    until_boundary(DateTime::now()).min(Duration::from_millis(LEASE_MS as u64))
                }
            };
            tokio::time::sleep(delay).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn expired_ledger_writer_cannot_publish_after_a_replica_takes_over() {
        let env = crate::Settings::from([
            (
                "MONGODB_URI".into(),
                std::env::var("TEST_MONGODB_URI").unwrap(),
            ),
            (
                "MONGODB_DATABASE".into(),
                format!("rust_api_test_{}", ObjectId::new()),
            ),
        ]);
        use std::sync::Arc;
        let store = Arc::new(store::Store::new(&env).await.unwrap());
        let writer = LedgerView::new(store.clone());
        let successor = LedgerView::new(store.clone());
        let at = DateTime::from_millis(WINDOW_MS * 12);
        let expires = DateTime::from_millis(at.timestamp_millis() + LEASE_MS);
        let Claim::Acquired(first) = writer.claim(at, 12, false).await.unwrap() else {
            panic!("first writer did not acquire the empty view")
        };
        assert_eq!(
            writer.read().await.err().unwrap().1,
            "catalog_data_unavailable"
        );
        assert!(
            matches!(successor.claim(at, 12, false).await.unwrap(), Claim::Wait(d) if d == Duration::from_millis(LEASE_MS as u64))
        );

        let mut counts = CatalogOverview {
            updated_at: at.try_to_rfc3339_string().unwrap(),
            total_problems: 0,
            unproved_problems: 0,
            proved_problems: 0,
            disproved_problems: 0,
            inscribed_discoverers: 0,
        };
        writer
            .views
            .update_one(
                doc! {"_id": OVERVIEW, "owner": first},
                doc! {"$set": {"leaseUntil": DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        assert!(writer.publish(first, 12, &counts).await.unwrap().is_none());
        let Claim::Acquired(second) = successor.claim(expires, 12, false).await.unwrap() else {
            panic!("expired lease prevented takeover")
        };
        assert!(writer.publish(first, 12, &counts).await.unwrap().is_none());
        counts.updated_at = expires.try_to_rfc3339_string().unwrap();
        assert!(successor
            .publish(second, 12, &counts)
            .await
            .unwrap()
            .is_some());
        assert!(writer.publish(first, 12, &counts).await.unwrap().is_none());
        assert!(
            matches!(writer.claim(expires, 12, false).await.unwrap(), Claim::Wait(d) if d == until_boundary(expires))
        );

        let next = DateTime::from_millis(WINDOW_MS * 13);
        assert!(matches!(
            writer.claim(next, 13, false).await.unwrap(),
            Claim::Acquired(_)
        ));
        let during_refresh = successor.read().await.unwrap();
        assert_eq!(during_refresh.total_problems, 0);
        assert_eq!(during_refresh.updated_at, counts.updated_at);
        store.db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn same_window_shared_changes_replace_one_row_and_replays_keep_the_latest_counts() {
        let env = crate::Settings::from([
            (
                "MONGODB_URI".into(),
                std::env::var("TEST_MONGODB_URI").unwrap(),
            ),
            (
                "MONGODB_DATABASE".into(),
                format!("rust_api_test_{}", ObjectId::new()),
            ),
        ]);
        let store = Arc::new(store::Store::new(&env).await.unwrap());
        let writer = LedgerView::new(store.clone());
        let follower = LedgerView::new(store.clone());
        let source = store.durable_collection("proofProblems");
        source
            .insert_one(doc! {
                "problemId": "L4H-20261207-120000-ABCD-Arithmetic", "stage": "ready"
            })
            .await
            .unwrap();

        let first = writer.build_shared().await.unwrap();
        source
            .insert_one(doc! {
                "problemId": "L4H-20261207-120001-ABCD-Geometry", "stage": "ready"
            })
            .await
            .unwrap();
        let second = writer.build_shared().await.unwrap();
        let latest: Publication = serde_json::from_slice(&second).unwrap();
        assert_eq!(latest.publication_sequence, 2);
        assert_eq!(latest.published.total_problems, 2);
        assert_eq!(latest.published.unproved_problems, 2);
        assert_eq!(writer.views.count_documents(doc! {}).await.unwrap(), 1);

        follower.apply_shared(&second).unwrap();
        let current = follower.feed.snapshot().unwrap();
        follower.apply_shared(&first).unwrap();
        follower.apply_shared(&second).unwrap();
        assert_eq!(follower.feed.snapshot().unwrap(), current);
        let mut invalid = latest;
        invalid.published.inscribed_discoverers = 3;
        assert!(follower
            .apply_shared(&serde_json::to_vec(&invalid).unwrap())
            .is_err());
        assert_eq!(follower.feed.snapshot().unwrap(), current);

        // Upgrade a legacy snapshot with no sequence and a cold local feed.
        writer
            .views
            .update_one(
                doc! {"_id": OVERVIEW},
                doc! {
                    "$unset": {"publicationSequence": ""}
                },
            )
            .await
            .unwrap();
        let cold = LedgerView::new(store.clone());
        let recovered = cold.build_shared().await.unwrap();
        let recovered: Publication = serde_json::from_slice(&recovered).unwrap();
        assert_eq!(recovered.published.total_problems, 2);
        assert_eq!(recovered.publication_sequence, 1);
        store.db.drop().await.unwrap();
    }
}
