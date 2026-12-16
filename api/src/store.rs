use super::*;
use mongodb::{
    bson::{doc, oid::ObjectId, Document},
    error::{ErrorKind, WriteFailure},
    options::{
        Acknowledgment, ClientOptions, CollectionOptions, IndexOptions, ReadConcern,
        ReturnDocument, WriteConcern,
    },
    Client, Collection, Database, IndexModel,
};
use tokio::sync::OnceCell;

pub(crate) const PROBLEMS: &str = "proofProblems";
pub(crate) const PROOF_RECORDS: &str = "proofRecords";
pub(crate) const PROOF_DUE_INDEX: &str = "proof_receipt_due";
const ID_UNAVAILABLE: ApiError =
    ApiError(StatusCode::SERVICE_UNAVAILABLE, "problem_id_unavailable");
const PROBLEM_ID_PREFIX: &str = "problemIdPrefix";
const PUBLICATION_REQUEST: &str = "publicationRequest";

// verus-boundary d89b448e858773aeda92112d59bda7623a872c412bbb974abd83fda22217d273 Decodes the MongoDB duplicate-key code from the driver's command and write error variants.
pub(crate) fn duplicate_key(error: &mongodb::error::Error) -> bool {
    match error.kind.as_ref() {
        ErrorKind::Command(error) => error.code == 11000,
        ErrorKind::Write(WriteFailure::WriteError(error)) => error.code == 11000,
        _ => false,
    }
}

// verus-boundary a9c6c6333a8b672054a0fad79a0efc05537181ae6f73703c1225a844032f50d5 Obtains a MongoDB collection using majority read concern and journaled majority write concern.
pub(crate) fn durable_collection(db: &Database, name: &str) -> Collection<Document> {
    let concern = WriteConcern::builder()
        .w(Acknowledgment::Majority)
        .journal(true)
        .build();
    db.collection_with_options(
        name,
        CollectionOptions::builder()
            .write_concern(concern)
            .read_concern(ReadConcern::majority())
            .build(),
    )
}

pub struct Store {
    pub db: Database,
    pub(crate) pool_size: u32,
    pub(crate) honors_projection: honors_projection::HonorsProjection,
    pub(crate) papers: OnceCell<Collection<Document>>,
    pub(crate) paper_trees: OnceCell<Collection<Document>>,
    pub(crate) paper_locations: OnceCell<Collection<Document>>,
    pub(crate) work_sources_prepared: OnceCell<mongodb::options::ReadConcern>,
    pub(crate) paper_draft_index: OnceCell<()>,
    threads: OnceCell<Collection<Document>>,
    grants: OnceCell<Collection<Document>>,
    problems: OnceCell<Collection<Document>>,
    proof_attempts: OnceCell<Collection<Document>>,
    pull_work: OnceCell<Collection<Document>>,
    proof_records: OnceCell<Collection<proofs::ProofRecord>>,
}
// verus-boundary 932b380cbd01c18f0fdd3354d4320e50116f72ff07043a560145bc9e8a5d14f5 Parses driver options and the environment value, applying verified mongo_pool_size before the shared MongoDB client is constructed.
pub(crate) async fn client_options(
    env: &Settings,
) -> std::result::Result<ClientOptions, Box<dyn Error>> {
    let mut opts = ClientOptions::parse(
        env.get("MONGODB_URI")
            .map(String::as_str)
            .unwrap_or("mongodb://127.0.0.1:27018/chrono_app"),
    )
    .await?;
    let configured = env
        .get("MONGODB_MAX_POOL_SIZE")
        .map(|value| value.parse::<u32>())
        .transpose()
        .map_err(|_| "MONGODB_MAX_POOL_SIZE must be a positive 32-bit integer")?;
    opts.max_pool_size = Some(
        crate::runtime_policy::mongo_pool_size(configured)
            .ok_or("MONGODB_MAX_POOL_SIZE must be positive")?,
    );
    opts.server_selection_timeout = Some(Duration::from_millis(3500));
    opts.max_idle_time = Some(Duration::from_secs(60));
    opts.command_event_handler = crate::telemetry::mongo_command_handler();
    if opts.command_event_handler.is_some() {
        opts.cmap_event_handler = opts.max_pool_size.map(|max| {
            crate::telemetry::mongo_pool_handler(
                &opentelemetry::global::meter("lean4human-api"),
                max,
            )
        });
    }
    Ok(opts)
}

impl Store {
    // verus-boundary 4f076b4bd5b456536be513448051f079d2b4c23c337c844172d01375005be74e Constructs the MongoDB client and lazy storage indexes and retains the driver's configured pool size for admission.
    pub async fn new(env: &Settings) -> std::result::Result<Self, Box<dyn Error>> {
        let options = client_options(env).await?;
        let pool_size = options
            .max_pool_size
            .ok_or("missing configured pool size")?;
        let client = Client::with_options(options)?;
        let configured = env
            .get("MONGODB_DATABASE")
            .map(|name| client.database(name));
        let db = crate::runtime_policy::configured_database(configured, client.default_database())
            .unwrap_or_else(|| client.database("chrono_app"));
        Ok(Self {
            db,
            pool_size,
            honors_projection: Default::default(),
            papers: OnceCell::new(),
            paper_trees: OnceCell::new(),
            paper_locations: OnceCell::new(),
            work_sources_prepared: OnceCell::new(),
            paper_draft_index: OnceCell::new(),
            threads: OnceCell::new(),
            grants: OnceCell::new(),
            problems: OnceCell::new(),
            proof_attempts: OnceCell::new(),
            pull_work: OnceCell::new(),
            proof_records: OnceCell::new(),
        })
    }
    // verus-boundary 9e775afd6f273e59347ff0dcbbf783ab2c78a3b1f6a2dcc6cf693680915652ef Creates unique problem ID, prefix and publication request indexes plus the accepted proof index on the durable MongoDB collection.
    pub async fn problems(&self) -> Result<&Collection<Document>> {
        self.problems
            .get_or_try_init(|| async {
                let problems = self.durable_collection(PROBLEMS);
                // A case-folded name match always shares the same immutable prefix.
                // Keep the full ID indexed for exact public lookup.
                let indexes = [
                    ("problemId", "proof_problem_id"),
                    (PROBLEM_ID_PREFIX, "proof_problem_id_prefix"),
                    (PUBLICATION_REQUEST, "proof_problem_publication_request"),
                ]
                .map(|(field, name)| {
                    IndexModel::builder()
                        .keys(doc! {field: 1})
                        .options(
                            IndexOptions::builder()
                                .name(name.to_owned())
                                .unique(true)
                                .partial_filter_expression(doc! {field: {"$type": "string"}})
                                .build(),
                        )
                        .build()
                });
                let accepted = IndexModel::builder()
                    .keys(doc! {"acceptedSolution.proofId": 1})
                    .build();
                let by_repository = IndexModel::builder()
                    .keys(doc! {"repository.id":1,"stage":1})
                    .build();
                problems
                    .create_indexes(indexes.into_iter().chain([accepted, by_repository]))
                    .await?;
                Ok(problems)
            })
            .await
    }

    // verus-boundary e0fb0dd78c18ba07907a597fbf4bad803b873b531ab4d89bb31e87fb43eae109 Runs tag migration writes and emits the MongoDB inventory with a separate deadline.
    pub(crate) async fn migrate_problem_tags(&self) -> crate::problems::CatalogResult<()> {
        let problems = self.durable_collection(PROBLEMS);
        let migrated = publishing::migrate_tag_keys(&problems).await?;
        // Inventory is diagnostic. Its deadline is independent of the migration writes.
        match tokio::time::timeout(
            crate::problems::MAX_TIME,
            self.tag_migration_receipt(&problems, migrated),
        )
        .await
        {
            Ok(Ok(receipt)) => tracing::info!(event = "catalog_tag_migration", %receipt),
            _ => tracing::warn!(
                event = "catalog_tag_inventory_unavailable",
                updated = migrated
            ),
        }
        Ok(())
    }

    // verus-boundary 1dddeb96b7c31ef1b424c8492f28dc75dc3278db4dfa02c8af4d907b318afbd9 Collects MongoDB collection names and mutation counts for the diagnostic receipt.
    pub(crate) async fn tag_migration_receipt(
        &self,
        problems: &Collection<Document>,
        migrated: u64,
    ) -> Result<Value> {
        // Return physical collection names from this app's database, including those
        // left by previous versions. Only the catalog is queried for document counts.
        let mut collections = self.db.list_collection_names().await?;
        collections.sort_unstable();
        let pending = problems
            .count_documents(publishing::pending_tag_migration())
            .await?;
        Ok(json!({
            "collections": collections,
            "updatedProblems": migrated, "pendingProblems": pending,
        }))
    }

    // verus-boundary cb4b05a3e80d52f5059fe979ded06bd14e51f39afb22cbf180b15b22da2b9f02 Applies the publication update against its MongoDB guard, retrying duplicate-key errors with the next candidate from problem_ids.
    pub async fn freeze_problem(
        &self,
        id: ObjectId,
        slug: &str,
        filter: Document,
        mut publication: Document,
    ) -> Result<Option<Document>> {
        let problems = self.problems().await?;
        for (name, prefix) in problem_ids::candidates(id, slug) {
            publication.insert("problemId", name);
            publication.insert(PROBLEM_ID_PREFIX, prefix);
            match problems
                .find_one_and_update(filter.clone(), doc! {"$set": &publication})
                .return_document(ReturnDocument::After)
                .await
            {
                Ok(updated) => return Ok(updated),
                Err(error) if duplicate_key(&error) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        // The longest suffix and timestamp together identify this ObjectId.
        Err(ID_UNAVAILABLE)
    }

    // verus-boundary 96bc97c4a32c2f1a201fed400bada20831dafac04193b51045c7922d97c908a3 Looks up the MongoDB publication by the publisher's scoped request key and digest.
    pub async fn matching_publication(
        &self,
        publisher: &auth::PublicationPublisher<'_>,
        key: &str,
        digest: &str,
    ) -> Result<Option<Document>> {
        let request = publisher
            .request_key(key)
            .map_err(|_| publishing::BAD_DATA)?;
        Ok(self
            .problems()
            .await?
            .find_one(doc! {
                PUBLICATION_REQUEST: request, "publicationDigest": digest,
            })
            .await?)
    }

    // verus-boundary c743ceeff9abe9dc49e39313f09fcd3443aa6fae9b9822b8e6c7b6d4d481e9a7 Allocates a MongoDB ObjectId, inserts candidate IDs and maps duplicate writes through the verified id_collision replay decision.
    pub async fn insert_publication(
        &self,
        publisher: &auth::PublicationPublisher<'_>,
        key: &str,
        slug: &str,
        digest: &str,
        mut row: Document,
    ) -> Result<Document> {
        let request = publisher
            .request_key(key)
            .map_err(|_| publishing::BAD_DATA)?;
        let problems = self.problems().await?;
        let id = ObjectId::new();
        row.extend(doc! {"_id": id, PUBLICATION_REQUEST: &request, "publicationDigest": digest});
        for (name, prefix) in problem_ids::candidates(id, slug) {
            row.insert("problemId", name);
            row.insert(PROBLEM_ID_PREFIX, prefix);
            match problems.insert_one(&row).await {
                Ok(_) => return Ok(row),
                Err(error) if duplicate_key(&error) => {
                    let existing = problems
                        .find_one(doc! {PUBLICATION_REQUEST: &request})
                        .await?;
                    let same_digest = existing
                        .as_ref()
                        .and_then(|row| row.get_str("publicationDigest").ok())
                        == Some(digest);
                    use crate::publication_policy::{id_collision, Collision};
                    match id_collision(existing, same_digest) {
                        Collision::Replay(original) => return Ok(original),
                        Collision::DifferentContent => {
                            return Err(ApiError(StatusCode::CONFLICT, "idempotency_conflict"))
                        }
                        Collision::LongerPrefix => {}
                    }
                    // The request is new. Reserve a longer public ID prefix on collision.
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(ID_UNAVAILABLE)
    }

    // verus-boundary 9810ac6891803807d7d697987e1603ed05ae619794002e22d7161e199f779d00 Opens a durable collection on this store's database.
    pub(crate) fn durable_collection(&self, name: &str) -> Collection<Document> {
        durable_collection(&self.db, name)
    }
    // verus-boundary d44a97787aefa67b708309206b3020d27808eb8d812e07a193ce61018068c8cf Opens the durable problems collection for conditional decision writes.
    pub fn problems_with_decisions(&self) -> Collection<Document> {
        self.durable_collection(PROBLEMS)
    }

    // verus-boundary 150855d4ae9a63b0b484c63ad8481325a1cb12815a6b880cdd119d3eca2dd3d0 Initializes the MongoDB thread collection and its two feed indexes through OnceCell.
    pub async fn threads(&self) -> Result<&Collection<Document>> {
        self.threads
            .get_or_try_init(|| async {
                let coll = self.db.collection("discussionThreads");
                let indexes = [
                    ("public_feed", doc! {"visibility":1,"_id":-1}),
                    ("owner_feed", doc! {"ownerType":1,"ownerId":1,"_id":-1}),
                ]
                .map(|(name, keys)| {
                    IndexModel::builder()
                        .keys(keys)
                        .options(IndexOptions::builder().name(name.to_owned()).build())
                        .build()
                });
                coll.create_indexes(indexes).await?;
                Ok(coll)
            })
            .await
    }
    // verus-boundary ea767519869b8024ca3d0c839e34cc7103ebfa142dd1a30b3db9fdb3231a19ca Initializes the MongoDB grants collection and its expiresAt TTL index through OnceCell.
    pub async fn grants(&self) -> Result<&Collection<Document>> {
        self.grants
            .get_or_try_init(|| async {
                let coll = self.db.collection("discussionOAuthGrants");
                coll.create_index(
                    IndexModel::builder()
                        .keys(doc! {"expiresAt":1})
                        .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
                        .build(),
                )
                .await?;
                Ok(coll)
            })
            .await
    }

    // verus-boundary 1637be9f03463a272798db56fc87fe7ac92a475ca3a8baed04b32b3e27753ec5 Opens the attempt collection and creates its expiration and receipt scheduling indexes.
    pub async fn proof_attempts(&self) -> Result<&Collection<Document>> {
        self.proof_attempts
            .get_or_try_init(|| async {
                let coll = self.durable_collection("proofWorkflowAttempts");
                coll.create_indexes([
                    IndexModel::builder()
                        .keys(doc! {"expiresAt": 1})
                        .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
                        .build(),
                    IndexModel::builder()
                        .keys(doc! {"receiptDueAt": 1})
                        .options(
                            IndexOptions::builder()
                                .name(PROOF_DUE_INDEX.to_owned())
                                .sparse(true)
                                .build(),
                        )
                        .build(),
                ])
                .await?;
                Ok(coll)
            })
            .await
    }

    // verus-boundary 2bac6763c88e8a0dece5bdd8a75f2a5708df8eea321420f6808b7b4485233ec7 Opens the durable pending PR work collection and creates its scheduling index.
    pub(crate) async fn pull_work(&self) -> Result<&Collection<Document>> {
        self.pull_work
            .get_or_try_init(|| async {
                let work = self.durable_collection("proofPullAdmissionWork");
                work.create_index(IndexModel::builder().keys(doc! {"dueAt":1}).build())
                    .await?;
                Ok(work)
            })
            .await
    }

    // verus-boundary 444c63cb2578e5f5dcabbc0055ea3a7839333778e0296e93b831b7cec237097a Opens the typed proof collection and creates the citation uniqueness and lookup indexes.
    pub async fn proof_records(&self) -> Result<&Collection<proofs::ProofRecord>> {
        self.proof_records
            .get_or_try_init(|| async {
                let coll = self.durable_collection(PROOF_RECORDS).clone_with_type();
                coll.create_indexes([
                    IndexModel::builder()
                        .keys(doc! {"repositoryId": 1, "targetDigest": 1, "proofSha": 1})
                        .options(IndexOptions::builder().unique(true).build())
                        .build(),
                    IndexModel::builder()
                        .keys(
                            doc! {"author.githubId": 1, "repositoryId": 1, "pullRequestNumber": 1},
                        )
                        .build(),
                ])
                .await?;
                Ok(coll)
            })
            .await
    }

    // verus-boundary 5b08c25419729b59e99b4b6788381dafc8a310dace68405a727072d5d3aa68a2 Initializes the registered portal problem indexes through the store.
    pub(crate) async fn initialize_catalog_indexes(&self) -> Result<()> {
        tokio::try_join!(self.problems(), self.proof_records())?;
        Ok(())
    }

    // verus-boundary 8bab72c79426ea5980608edcaea158e8c2d7f98d35ea8e02a0754bfe68de1528 Persists immutable evidence and returns whether MongoDB installed the first proof decision for the indexed registration.
    pub async fn insert_verified_proof(
        &self,
        binding: Document,
        evidence: Document,
    ) -> Result<bool> {
        let problem_id = evidence
            .get_str("problemId")
            .ok()
            .filter(|id| problem_ids::valid(id))
            .ok_or(CHANGED)?
            .to_owned();
        let registration_fields = [
            ("installationId", "repository.installationId"),
            ("repositoryId", "repository.id"),
            ("targetId", "target.id"),
            ("targetDigest", "target.digest"),
            ("baselineSha", "target.baselineSha"),
        ];
        let equality = registration_fields
            .map(|(source, target)| {
                binding.get_str(source).map(|value| {
                    doc! {"$eq": [format!("${target}"), {"$literal": value}]}
                })
            })
            .into_iter()
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| CHANGED)?;
        let mut registration = problems::ready();
        registration.extend(doc! {"problemId": &problem_id, "$expr": {"$and": equality}});
        let problems = self.problems_with_decisions();
        let collation = problems::catalog_collation();
        let Some(problem) = problems
            .find_one(registration.clone())
            .projection(doc! {"_id": 1, "proofDecision": 1})
            .collation(collation.clone())
            .await?
        else {
            return Err(CHANGED);
        };
        let records = self.proof_records().await?.clone_with_type::<Document>();
        let key = doc! {
            "repositoryId": binding.get_str("repositoryId").map_err(|_| CHANGED)?,
            "targetDigest": binding.get_str("targetDigest").map_err(|_| CHANGED)?,
            "proofSha": evidence.get_str("proofSha").map_err(|_| CHANGED)?,
        };
        registration.insert("_id", problem.get("_id").ok_or(CHANGED)?);
        let decided = problem.contains_key("proofDecision");
        let eligible =
            proofs::verified_proofs(proofs::registered_proofs(binding.clone(), &problem_id));
        let prior = if decided {
            None
        } else {
            records
                .find_one(eligible.clone())
                .projection(doc! {"_id": 1})
                .sort(doc! {"problemId": 1, "_id": 1})
                .collation(collation.clone())
                .await?
        };
        use crate::runtime_policy::Citation;
        let mut recovered = false;
        let publish_candidate = match crate::runtime_policy::first_citation(decided, prior) {
            Citation::AlreadyPublished => false,
            Citation::Recover(prior) => {
                // Reserve the recovered citation before inserting a competing record.
                recovered = Self::publish_proof_decision(&problems, &registration, &prior).await?;
                false
            }
            Citation::PublishCandidate => true,
        };

        let mut record = evidence;
        record.extend(binding);
        // Retain the first citation for each commit. The original archive of
        // every verified attempt is stored separately in the attempt inbox.
        records
            .update_one(key.clone(), doc! {"$setOnInsert": record})
            .upsert(true)
            .collation(collation.clone())
            .await?;
        let mut candidate = eligible;
        candidate.extend(key);
        let citation = records
            .find_one(candidate)
            .projection(doc! {"_id": 1})
            .collation(collation)
            .await?
            .ok_or(CHANGED)?;
        if publish_candidate
            && Self::publish_proof_decision(&problems, &registration, &citation).await?
        {
            return Ok(true);
        }
        // A later citation may validate a published literature annotation even when
        // the first decision has already been installed.
        crate::problems::public_evidence::refresh_one(self, &problem_id).await?;
        Ok(recovered)
    }

    // verus-boundary dd560e713ba58da3941fce0b8fb48e2fe61bfdaa0f2dcdb615164e7fec45d6dc Conditionally publishes the first MongoDB decision and confirms an existing concurrent winner from the same ready registration.
    async fn publish_proof_decision(
        problems: &Collection<Document>,
        registration: &Document,
        citation: &Document,
    ) -> Result<bool> {
        let collation = problems::catalog_collation();
        // Overlapping publishers can propose different citations. The first durable
        // decision wins, scoped to the original ready registration.
        let mut unset = registration.clone();
        unset.insert("proofDecision", doc! {"$exists": false});
        if crate::problems::public_evidence::publish(
            problems,
            unset,
            doc! {"$set": {"proofDecision": citation.get_object_id("_id").map_err(|_| CHANGED)?}},
            ReturnDocument::Before,
        )
        .await?
        .is_none()
        {
            let mut decided = registration.clone();
            decided.insert("proofDecision", doc! {"$type": "objectId"});
            if problems
                .find_one(decided)
                .projection(doc! {"_id": 1})
                .collation(collation)
                .await?
                .is_none()
            {
                return Err(CHANGED);
            }
            return Ok(false);
        }
        Ok(true)
    }
}
