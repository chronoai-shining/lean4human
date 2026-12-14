use super::*;
use crate::catalog_policy::{self, HonorCategory, HonorClassification};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query},
};
use futures_util::TryStreamExt;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{doc, serialize_to_document, Binary, Bson, DateTime, Document};
use mongodb::{
    options::{Collation, Hint, ReturnDocument},
    Collection,
};
use ring::hmac;
use serde::de::{value::MapAccessDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};

mod acceptance;
mod policy;
mod pull_work;
pub(crate) use acceptance::recover_accepted_solutions;
pub(crate) use policy::{evidence_id, pinned_registry, Checker, EvidenceId};
pub(crate) use policy::{retry_problem_input, source_review_head, SourceReviewHead};
mod receipt;

const MAX_WORKFLOW_BODY: usize = 25 * 1024 * 1024;
const MAX_WORKFLOW_DEPTH: usize = 64;
const INBOX_RETENTION_MS: i64 = 90 * 24 * 60 * 60 * 1_000;
const RECEIPT_BATCH_SIZE: usize = 8;
const RECEIPT_LEASE_MS: i64 = 120_000;
const RECEIPT_TIMEOUT: Duration = Duration::from_secs(75);
const RECEIPT_STORAGE_TIMEOUT: Duration = Duration::from_secs(8);
const RECEIPT_MAX_RETRIES: i32 = 5;
const RECEIPT_MAX_CLAIMS: i32 = 1 + RECEIPT_MAX_RETRIES;
const VERIFICATION_TIMED_OUT: &str = "verification_timed_out";
const RECEIPT_STORAGE_TIMED_OUT: ApiError =
    ApiError(StatusCode::SERVICE_UNAVAILABLE, "receipt_storage_timed_out");
const AUTHOR_RETRY_MS: i64 = 15 * 60 * 1_000;
const PAGE_SIZE: usize = 50;
const PROOF_SHA_PATTERN: &str = r"^[0-9a-f]{40}([0-9a-f]{24})?\z";
const SHA256_PATTERN: &str = r"^[0-9a-f]{64}\z";
pub(crate) const GITHUB_ID_PATTERN: &str = r"^[1-9][0-9]{0,19}\z";
const WEBHOOK_UNAVAILABLE: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "github_webhook_unavailable",
);
const BAD_SIGNATURE: ApiError = ApiError(StatusCode::UNAUTHORIZED, "invalid_github_signature");
const BAD_REGISTRY: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "invalid_proof_registration",
);
const MERGE_UNKNOWN: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "proof_merge_outcome_unknown",
);
const MERGE_LOCKED: ApiError = ApiError(StatusCode::CONFLICT, "proof_merge_in_progress");

#[derive(Deserialize)]
struct GithubId {
    id: u64,
}

#[derive(Deserialize)]
struct WorkflowEvent {
    action: String,
    #[serde(default, deserialize_with = "present_object")]
    installation: Option<Object<GithubId>>,
    repository: Object<GithubId>,
    workflow_run: Object<WorkflowRun>,
}

#[derive(Deserialize)]
struct WorkflowRun {
    id: u64,
    run_attempt: i64,
    workflow_id: u64,
    repository: Object<GithubId>,
    status: String,
    conclusion: Option<String>,
    path: Option<String>,
    event: Option<String>,
    head_branch: Option<String>,
    head_sha: Option<String>,
    head_repository: Option<Object<GithubId>>,
}

// Serde's derived struct visitor also accepts positional sequences. The webhook
// contract permits named JSON objects for each field that represents an object.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    // verus-boundary 65ab63540ebd08e706dafc78688afea0daa226c6ea4b3b54932c46429fd77c3a Uses Serde's map visitor to decode the webhook's named JSON objects.
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> std::result::Result<Self, D::Error> {
        struct ObjectVisitor<T>(std::marker::PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            // verus-boundary 027cdc7bc1e995ddc92597b062cb4092c9ac477811c496b6b16b939d98223a29 Writes the expected JSON object type into Serde's error formatter.
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }

            // verus-boundary 8ed85b4bbc25b80d9ef4398add731b2865864e9daff216c44e250edcfd34879b Passes the Serde MapAccess handle to the requested object's Deserialize implementation.
            fn visit_map<M: MapAccess<'de>>(
                self,
                map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }

        input.deserialize_map(ObjectVisitor(std::marker::PhantomData))
    }
}

// verus-boundary 18ebf3e3525e7ffab1cb2b4be7867533aedf6777a8f850ea92480fe08020688d Deserializes a present optional webhook field with the object-only Serde visitor.
fn present_object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> std::result::Result<Option<Object<T>>, D::Error> {
    Object::deserialize(input).map(Some)
}

// verus-boundary 170438d1b4eb6738b6234ed10754bb83ce50c8336648d604b7984bb8d17d1f83 Reads HTTP payload bytes, applies nesting to every UTF-8 byte, and invokes Serde to reject malformed or trailing JSON.
fn parse_event<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T> {
    if body.len() > MAX_WORKFLOW_BODY {
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"));
    }
    let malformed = invalid("invalid_github_workflow_event");
    let body = std::str::from_utf8(body).map_err(|_| malformed)?;
    // GitHub adds fields independently of this consumer. Bound their nesting
    // as well, then let serde validate JSON syntax and the fields we consume.
    let mut state = policy::Nesting {
        depth: 0,
        quoted: false,
        escaped: false,
    };
    for byte in body.bytes() {
        state = policy::nesting(state, byte, MAX_WORKFLOW_DEPTH).ok_or(malformed)?;
    }
    let mut input = serde_json::Deserializer::from_str(body);
    let Object(event) = Object::deserialize(&mut input).map_err(|_| malformed)?;
    input.end().map_err(|_| malformed)?;
    Ok(event)
}

struct Registration {
    problem_id: String,
    installation_id: String,
    repository_id: String,
    target_id: String,
    target_digest: String,
    baseline_sha: String,
}

impl Registration {
    // verus-boundary 97e3c27b849ea3550d3b20eb336f32a2b0a2e0f46595b80d4a994e653949f9e8 Decodes target and repository fields from MongoDB and validates the registered problem ID and baseline commit.
    fn read(problem: &Document) -> Result<Self> {
        let repository = problem
            .get_document("repository")
            .map_err(|_| BAD_REGISTRY)?;
        let target = problem.get_document("target").map_err(|_| BAD_REGISTRY)?;
        let baseline_sha = registered_str(target, "baselineSha")?;
        if !sha(baseline_sha) {
            return Err(BAD_REGISTRY);
        }
        let problem_id = registered_str(problem, "problemId")?;
        if !crate::problem_ids::valid(problem_id) {
            return Err(BAD_REGISTRY);
        }

        Ok(Self {
            problem_id: problem_id.to_owned(),
            installation_id: stored_id(repository, "installationId")?,
            repository_id: stored_id(repository, "id")?,
            target_id: registered_str(target, "id")?.to_owned(),
            target_digest: registered_str(target, "digest")?.to_owned(),
            baseline_sha: baseline_sha.to_owned(),
        })
    }

    // verus-boundary 5066b67b5f219b2e4b03d85784a62f3bd503558e136aac5f36b89c05a4c5dabe Forwards this stored registration's five frozen identifiers to the BSON proof_binding builder.
    fn proof_filter(&self) -> Document {
        proof_binding(
            &self.installation_id,
            &self.repository_id,
            &self.target_id,
            &self.target_digest,
            &self.baseline_sha,
        )
    }
}

// verus-boundary 0726f8531751b2b1661b438528dcba15f79103da3fb8929e1b30371fc8d4c0e2 Builds the MongoDB equality filter for installation, repository, target, digest and baseline.
pub(crate) fn proof_binding(
    installation_id: &str,
    repository_id: &str,
    target_id: &str,
    target_digest: &str,
    baseline_sha: &str,
) -> Document {
    doc! {
        "installationId": installation_id,
        "repositoryId": repository_id,
        "targetId": target_id,
        "targetDigest": target_digest,
        "baselineSha": baseline_sha
    }
}

pub(crate) use policy::ProofVerdict;
use policy::ReceiptStatus;

impl ProofVerdict {
    // verus-boundary ae38154fd46cdc1c519e3fca6cd5819ff2bc592bb26d63493e03224411cad510 Adds the verified verdict string and the receipt schema to the MongoDB query.
    pub(crate) fn filter(self, mut filter: Document) -> Document {
        filter.insert("verdict", self.as_str());
        verified_proofs(filter)
    }
}

// verus-boundary d710ab61888965c65c7eb9b8c9fc7f465b88bd02e21c15ac4590ae9005864172 Constructs the MongoDB JSON schema and expressions that select receipts with typed identifiers and evidence digests.
pub(crate) fn verified_proofs(mut filter: Document) -> Document {
    let ids = doc! {"bsonType": "string", "pattern": GITHUB_ID_PATTERN};
    let sha256 = doc! {"bsonType": "string", "pattern": SHA256_PATTERN};
    // The verifier has always written exact attempt identity and these receipt
    // digests. A verdict or run URL alone is insufficient evidence.
    filter.insert("$jsonSchema", doc! {
        "required": ["_id", "verdict", "proofSha", "installationId", "repositoryId", "targetId",
                     "targetDigest", "baselineSha", "runId", "runAttempt", "pullRequestNumber",
                     "receiptEvidence"],
        "anyOf": [
            {
                "not": {"required": ["trureturingRevision"]}
            },
            {
                "required": ["trureturingRevision"],
                "properties": {"receiptEvidence": {"properties": {"checkerRevision": {"enum":
                    provisioning::PAPER_POLICIES.iter().filter(|policy| policy.resolve_upstream)
                        .map(|policy| policy.checker).collect::<Vec<_>>()
                }}}}
            },
        ],
        "properties": {
            "trureturingRevision": {"bsonType": "string", "pattern": r"^[0-9a-f]{40}\z"},
            "_id": {"bsonType": "objectId"},
            "verdict": {"enum": ["proved", "disproved"]},
            "proofSha": {"bsonType": "string", "pattern": PROOF_SHA_PATTERN},
            "installationId": &ids,
            "repositoryId": &ids,
            "targetId": {"bsonType": "string", "minLength": 1},
            "targetDigest": &sha256,
            "baselineSha": {"bsonType": "string", "pattern": PROOF_SHA_PATTERN},
            "runId": &ids,
            "runAttempt": {"bsonType": ["int", "long"], "minimum": 1_i64},
            "runUrl": {"bsonType": ["string", "null"]},
            "pullRequestNumber": &ids,
            "receiptEvidence": {
                "bsonType": "object",
                "required": ["workflowRevision", "checkerRevision", "checkSuiteNodeId",
                             "artifactId", "artifactDigest", "inputDigest", "kernelLogSha256"],
                "anyOf": [
                    {"not": {"required": ["workflowKind"]},
                     "properties": {
                        "workflowRevision": {"enum": receipt::ACCEPTED_REVISIONS},
                        "checkerRevision": {"enum": [receipt::CHECKER]},
                     }},
                    {"required": ["workflowKind"],
                     "properties": {
                        "workflowKind": {"enum": [receipt::TOPIC_SOURCE]},
                        "workflowRevision": {"bsonType": "string", "pattern": PROOF_SHA_PATTERN},
                        "checkerRevision": {"enum": provisioning::PAPER_POLICIES.map(|policy| policy.checker)},
                     }},
                ],
                "properties": {
                    "checkSuiteNodeId": {"bsonType": "string", "minLength": 1},
                    "artifactId": &ids,
                    "artifactDigest": {"bsonType": "string", "pattern": r"^sha256:[0-9a-f]{64}\z"},
                    "inputDigest": &sha256,
                    "kernelLogSha256": &sha256
                }
            }
        }
    });
    filter
}

// verus-boundary 7c01ba7f08b54cd90508362b7964754ce1221464d715a0cfe4bf7f2585d1bf6c Adds scoped or historical problem identity selection to a MongoDB receipt binding.
pub(crate) fn registered_proofs(mut binding: Document, problem_id: &str) -> Document {
    binding.insert(
        "$or",
        [
            doc! {"problemId": {"$exists": false}},
            doc! {"$expr": {"$eq": ["$problemId", problem_id]}},
        ],
    );
    binding
}

// verus-boundary 59a353b0063172effbb56236adad77ae184ba29e7eea97ea18e5ad7ee80a12f0 Builds MongoDB field references for the catalog's frozen repository and target binding.
pub(crate) fn catalog_binding() -> Document {
    proof_binding(
        "$repository.installationId",
        "$repository.id",
        "$target.id",
        "$target.digest",
        "$target.baselineSha",
    )
}

// verus-boundary f9b641e9506a32f782dcafefbd2809052156969b1e45d1886be78a417c13a647 Builds MongoDB aggregation equality expressions for each indexed receipt-binding field.
pub(crate) fn receipt_equalities(binding_prefix: &str) -> Vec<Document> {
    catalog_binding()
        .keys()
        .map(|field| doc! {"$eq": [format!("${field}"), format!("{binding_prefix}{field}")]})
        .collect()
}

// Both the public conclusion and an annotated solution must belong to this
// exact published target and satisfy the same receipt verification criteria.
// verus-boundary 5f24ed7c56808f4aa228bc4d9b922af5ee8ef33813a6b0ef046cf1e0f0a065fa Assembles a MongoDB lookup pipeline for the verified receipt and requested projection.
fn receipt_lookup(
    as_field: &str,
    variables: Document,
    selection: Document,
    projection: Document,
) -> Document {
    let equality = receipt_equalities("$$");
    let mut bindings = catalog_binding();
    bindings.insert("problem", "$problemId");
    bindings.extend(variables);
    doc! {
        "$lookup": {
            "from": store::PROOF_RECORDS,
            "localField": "repository.id",
            "foreignField": "repositoryId",
            "let": bindings,
            "pipeline": [
                {"$match": verified_proofs(doc! {"$expr": {"$and": equality}})},
                {"$match": registered_proofs(doc! {"$expr": selection}, "$$problem")},
                {"$sort": {"_id": 1}},
                {"$limit": 1},
                {"$project": projection}
            ],
            "as": as_field
        }
    }
}

// verus-boundary c632518b32311b12328a7793edf34c27b1beb1e83a6df20c3398694094d867a4 Emits the MongoDB condition for a selected proof decision or a historical unscoped receipt.
fn selected_decision(decision: &str) -> Document {
    doc! {"$cond": [
        {"$eq": [{"$type": decision}, "missing"]},
        {"$eq": [{"$type": "$problemId"}, "missing"]},
        {"$eq": ["$_id", decision]}
    ]}
}

// verus-boundary d6cf87f4b707c44dec4457d13aaf87afa1843352e48ca16de922026323d318d9 Constructs the MongoDB receipt lookup for the catalog proof decision.
pub(crate) fn with_proof_decision() -> Document {
    receipt_lookup(
        "proofConclusion",
        doc! {"decision": "$proofDecision"},
        selected_decision("$$decision"),
        doc! {"_id": 0, "verdict": 1},
    )
}

// verus-boundary 919a512b722915c9cfec089b1894f4e35ae62ae64d084236dcc45d8b43c7259e Emits MongoDB expressions matching the accepted proof, repository URL, author ID and merge commit.
pub(crate) fn accepted_solution(proof: &str, merge: &str, repository_url: &str) -> Document {
    doc! { "$and": [
        {"$eq": ["$_id", proof]},
        problems::valid_repository_url(repository_url),
        {"$eq": [{"$type": "$author.login"}, "string"]},
        {"$ne": ["$author.login", ""]},
        {"$regexMatch": {
            "input": {"$cond": [{"$eq": [{"$type": "$author.githubId"}, "string"]}, "$author.githubId", ""]},
            "regex": GITHUB_ID_PATTERN
        }},
        {"$lte": [
            {"$convert": {"input": "$author.githubId", "to": "decimal", "onError": null, "onNull": null}},
            {"$toDecimal": u64::MAX.to_string()}
        ]},
        {"$regexMatch": {
            "input": {"$cond": [{"$eq": [{"$type": merge}, "string"]}, merge, ""]},
            "regex": r"^[0-9a-f]{40}\z"
        }}
    ]}
}

// verus-boundary 0929567f42f765227cbd692525cb3e4dd1719f056e4b2806e9a0458769cc9a94 Builds the MongoDB join for accepted receipt identity, citation and author fields.
pub(crate) fn with_accepted_solution() -> Document {
    receipt_lookup(
        "acceptedSolutionReceipt",
        doc! { "proof": "$acceptedSolution.proofId", "merge": "$acceptedSolution.mergeSha", "url": "$repository.url" },
        accepted_solution("$$proof", "$$merge", "$$url"),
        doc! {"_id": 1, "author": 1, "verdict": 1, "pullRequestNumber": 1, "pullRequestCreatedAt": 1,
        "runId": 1, "runAttempt": 1, "runUrl": 1, "proofSha": 1, "trureturingRevision": 1},
    )
}

// A full board joins by an indexed equality, then validates the unwound
// receipts together. The target, problem ID and evidence checks are the same
// ones used by a single-problem lookup.
// verus-boundary acb6833352f6ac6f71c3095929456fab572cb47b10791746c88dccf70c118b03 Builds the indexed lookup, unwind and matching stages used for a batch of catalog receipts.
fn batch_receipts(
    local_field: &str,
    foreign_field: &str,
    mut catalog_fields: Document,
    selection: Document,
) -> [Document; 4] {
    catalog_fields.insert("binding", catalog_binding());
    catalog_fields.insert("problemId", "$problemId");
    let mut matches = receipt_equalities("$catalog.binding.");
    matches.push(selection);
    let filter = registered_proofs(doc! {"$expr": {"$and": matches}}, "$catalog.problemId");
    [
        doc! {"$lookup": {"from": store::PROOF_RECORDS, "localField": local_field,
        "foreignField": foreign_field, "as": "receipt"}},
        doc! {"$unwind": "$receipt"},
        doc! {"$replaceWith": {"$mergeObjects": ["$receipt", {"catalog": catalog_fields}]}},
        doc! {"$match": verified_proofs(filter)},
    ]
}

// Produce a marker for each proven or disproven catalog row. Any valid
// legacy decision is sufficient to exclude that row from the open board.
// verus-boundary a9a4a36f6751e3ae58abb5494f1c26e38eef718feace01b99687ab2050cc9bb3 Project the verified MongoDB receipt join onto unique catalog problem IDs.
pub(crate) fn settled_catalog_rows() -> Vec<Document> {
    let mut stages = vec![doc! {"$match": problems::ready()}];
    stages.extend(batch_receipts(
        "repository.id",
        "repositoryId",
        doc! {"decision": "$proofDecision"},
        selected_decision("$catalog.decision"),
    ));
    stages.push(doc! {"$project": {"_id": "$catalog.problemId", "settled": {"$literal": true}}});
    stages
}

// verus-boundary d2587cef13723f8d93a726c2dc024b90bb1841f7a98ebe633571f6c6b36d2c17 Builds a verified-receipt MongoDB query matching the author's stable GitHub ID.
pub(crate) fn author_receipts(github_id: &str) -> Document {
    verified_proofs(doc! {
        "author.githubId": github_id,
        "$expr": {"$eq": ["$author.githubId", github_id]},
    })
}

// The receipt-first inverse of the catalog join. An explicit receipt problem ID
// and all five frozen binding fields must agree even when a repository is reused.
// verus-boundary a273e160d3332708d177cf8b8481f2ecf704a9dc098c323ccff59d65791513d8 Projects receipt bindings and emits the inverse MongoDB lookup for matching catalog problems.
pub(crate) fn author_problem_lookup(mut projection: Document) -> Document {
    let mut filter = problems::ready();
    let binding = catalog_binding();
    let mut variables = doc! {"citationProblem": "$problemId"};
    let mut matches = Vec::new();
    for (field, path) in binding.iter() {
        variables.insert(field, format!("${field}"));
        matches.push(doc! {"$eq": [path, format!("$${field}")]});
    }
    matches.push(doc! {"$or": [
        {"$eq": [{"$type": "$$citationProblem"}, "missing"]},
        {"$eq": ["$problemId", "$$citationProblem"]}
    ]});
    filter.insert("$expr", doc! {"$and": matches});
    filter.extend(
        doc! {"title": {"$type": "string", "$ne": ""}, "repository.url": {"$type": "string"}},
    );
    let pipeline = [
        doc! {"$match": filter},
        doc! {"$sort": {"problemId": -1}},
        doc! {"$limit": 1},
    ];
    projection.insert("_id", 0);
    projection.insert("problemId", 1);
    doc! {"$lookup": {
        "from": store::PROBLEMS, "localField": "repositoryId", "foreignField": "repository.id",
        "let": variables, "pipeline": pipeline.into_iter().chain([doc! {"$project": projection}]).collect::<Vec<_>>(),
        "as": "problem"
    }}
}

pub(crate) use policy::ProofHonorsTotals;

impl ProofHonorsTotals {
    // verus-boundary 50c36187a61f972f22f4a092d7875f22b260b3be4b1ebe104e40eb319253eacb Passes the serialized honors counters to the verified proof_honors_totals_consistent function.
    pub(crate) fn consistent(&self) -> bool {
        catalog_policy::proof_honors_totals_consistent(
            self.accepted_solutions,
            self.formalizations,
            self.open_resolutions,
            self.uncategorized,
            self.other_source_forms,
            self.proved,
            self.disproved,
        )
    }

    // verus-boundary 6127880e72645ae280ba8c271dd402c31a4b4913c2278c0458c484737dade9eb Passes the v1 category and explicit-other subset to the verified checked_add transition.
    pub(crate) fn with_receipt(
        &self,
        classification: HonorClassification,
        verdict: ProofVerdict,
    ) -> Option<Self> {
        self.checked_add(
            matches!(classification.category, HonorCategory::Formalization),
            matches!(classification.category, HonorCategory::OpenResolution),
            classification.other_source_form,
            verdict,
        )
    }
}

// verus-boundary a96aa6f77983469ad7c91f06a45dd4ed5ec00f3443460a194a35f30b00386191 Emits the MongoDB lookup matching one annotated contribution reference to the registered proof.
pub(crate) fn with_contribution_receipt() -> Document {
    // Publishing permits one annotated contribution. Select its reference as a
    // unit so its kind and SHA always describe the same source.
    let reference = doc! {"$arrayElemAt":[{"$filter":{
        "input":{"$ifNull":["$references",[]]}, "as":"ref",
        "cond":{"$and":[
            {"$eq":[{"$type":"$$ref.role"},"string"]},
            {"$eq":[{"$type":"$$ref.contribution"},"object"]}
        ]}
    }},0]};
    receipt_lookup(
        "contributionReceipt",
        doc! {
            "reference": reference,
            "verdict": decision_verdict(),
        },
        doc! {"$and": [
            {"$eq": ["$proofSha", "$$reference.contribution.proofSha"]},
            {"$eq": ["$verdict", "$$verdict"]},
            {"$or":[
                {"$in":["$$reference.contribution.kind",["open-resolution","special-case"]]},
                {"$and":[
                    {"$eq":["$verdict","proved"]},
                    {"$in":["$$reference.contribution.kind",["formalized-proof","independent-proof"]]}
                ]}
            ]}
        ]},
        doc! {"_id":0, "proofSha":1, "kind":"$$reference.contribution.kind"},
    )
}

// verus-boundary 1d0f41c002bdbd78111423f2ea3d2c06e460351b78a594306765447910a4e6fc Emits the MongoDB expression reading the first joined proof conclusion's verdict.
pub(crate) fn decision_verdict() -> Document {
    doc! {"$arrayElemAt": ["$proofConclusion.verdict", 0]}
}

// verus-boundary de953b4e2923948e3ba3af24c6db8f47621429dec5145d511fe1d58a9e0e396a Reads a required nonempty string from the MongoDB registration or returns its registry error.
fn registered_str<'a>(doc: &'a Document, field: &str) -> Result<&'a str> {
    doc.get_str(field)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or(BAD_REGISTRY)
}

// verus-boundary bce123560a83e7a3352b38db81f9e54ea7f8c54bff46b602cea75c2d2e4bf5bf Supplies the standard library's u64 parse result and original bytes to the public ID verifier.
pub(crate) fn decimal(value: &str) -> bool {
    policy::evidence_id(
        policy::EvidenceId::Public(value.parse::<u64>().is_ok()),
        value,
    )
}

// verus-boundary 8fa36b6b9f1c654a2108a769535b0e64c2eb6ff40b9e37458dc734921daae891 Reads the named BSON ID and validates it using the public decimal parser.
fn stored_id(doc: &Document, field: &str) -> Result<String> {
    let id = registered_str(doc, field)?;
    if decimal(id) {
        Ok(id.to_owned())
    } else {
        Err(BAD_REGISTRY)
    }
}

// verus-boundary 56a555379ce7051fa02db2a960da2994ee4d78c0c91a29464ee5958b66fe0163 Forwards a Git object ID to the evidence_id verifier for its supported Git digest widths.
pub(crate) fn sha(value: &str) -> bool {
    policy::evidence_id(policy::EvidenceId::Git, value)
}

// verus-boundary 1a38b4c5ff5b3c3020480e2a003523c5932721a344617b3147595fca66d64524 Decodes the HTTP hook's single SHA-256 signature and verifies the body with ring HMAC.
fn verify_signature(key: &hmac::Key, headers: &HeaderMap, body: &[u8]) -> Result<()> {
    let mut signatures = headers.get_all("x-hub-signature-256").iter();
    let value = signatures
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("sha256="))
        .filter(|value| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(BAD_SIGNATURE)?;
    if signatures.next().is_some() {
        return Err(BAD_SIGNATURE);
    }

    let mut signature = [0u8; 32];
    for (i, byte) in signature.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| BAD_SIGNATURE)?;
    }
    hmac::verify(key, body, &signature).map_err(|_| BAD_SIGNATURE)
}

// verus-boundary 2c12fc9c573b88f40b8301a89ff26088346e75026a8b27a0c638af2f4be8f8d0 Verifies the GitHub HMAC and passes workflow observations to source_review_wakeup and problem_input_wakeup before durable intake.
async fn webhook(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Result<StatusCode> {
    let received = std::time::Instant::now();
    if body.len() > MAX_WORKFLOW_BODY {
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"));
    }
    let app_signature = app
        .github_webhook_key
        .as_ref()
        .is_some_and(|key| verify_signature(key, &headers, &body).is_ok());
    let repository_signature = app
        .github_repository_webhook_key
        .as_ref()
        .is_some_and(|key| verify_signature(key, &headers, &body).is_ok());
    if !app_signature && !repository_signature {
        if app.github_webhook_key.is_none() && app.github_repository_webhook_key.is_none() {
            return Err(WEBHOOK_UNAVAILABLE);
        }
        return Err(BAD_SIGNATURE);
    }

    if headers.get("x-github-event").and_then(|v| v.to_str().ok())
        == Some("github_app_authorization")
    {
        return app.github.revoke(app_signature, &body).await;
    }
    if headers.get("x-github-event").and_then(|v| v.to_str().ok()) == Some("pull_request") {
        let status = tokio::time::timeout(
            RECEIPT_STORAGE_TIMEOUT,
            record_pull_event(&app, &body, repository_signature),
        )
        .await
        .map_err(|_| WEBHOOK_UNAVAILABLE)??;
        tracing::info!(
            event = "github_pull_webhook_intake",
            http_status = status.as_u16(),
            elapsed_ms = received.elapsed().as_millis() as u64
        );
        return Ok(status);
    }
    if headers.get("x-github-event").and_then(|v| v.to_str().ok()) != Some("workflow_run") {
        return Ok(StatusCode::NO_CONTENT);
    }

    let event: WorkflowEvent = parse_event(&body)?;
    let Object(run) = event.workflow_run;
    let repository_id = event.repository.0.id;
    let capture_source = event.action == "in_progress"
        && run.status == "in_progress"
        && receipt::can_capture_source(run.path.as_deref(), run.event.as_deref());
    let completed = event.action == "completed" && run.status == "completed";
    let successful = completed && run.conclusion.as_deref() == Some("success");
    let skipped = run.conclusion.as_deref() == Some("skipped");
    let review_completion = policy::source_review_wakeup(
        completed,
        successful,
        skipped,
        run.conclusion.as_deref() == Some("failure"),
        run.path.as_deref() == Some(provisioning::PROOF_WORKFLOW),
        run.event.as_deref() == Some("pull_request_target"),
    );
    let review_branch = run
        .head_branch
        .as_deref()
        .filter(|branch| review_completion && branch.starts_with("feat/source-review-"));
    if !capture_source && !successful && review_branch.is_none() {
        return Ok(StatusCode::NO_CONTENT);
    }
    if run.id == 0
        || run.run_attempt <= 0
        || run.workflow_id == 0
        || repository_id == 0
        || run.repository.0.id != repository_id
        || event
            .installation
            .as_ref()
            .is_some_and(|installation| installation.0.id == 0)
    {
        return Err(invalid("invalid_github_workflow_identity"));
    }

    if event.installation.is_none() && !repository_signature {
        return Ok(StatusCode::NO_CONTENT);
    }

    let problem_input = run.path.as_deref() == Some(provisioning::PROBLEM_INPUT_WORKFLOW);
    if problem_input
        || review_branch.is_some()
        || run.path.as_deref() == Some(provisioning::PUBLISH_WORKFLOW)
    {
        let Some(head) = run.head_sha.as_deref().filter(|head| sha(head)) else {
            return Ok(StatusCode::NO_CONTENT);
        };
        let trigger = run.event.as_deref().unwrap_or("");
        let same_repo = run.head_repository.as_ref().map(|repo| repo.0.id) == Some(repository_id);
        let main = run.head_branch.as_deref() == Some("main");
        if problem_input {
            if !policy::problem_input_wakeup(
                successful,
                repository_signature,
                same_repo,
                main,
                trigger == "push",
            ) {
                return Ok(StatusCode::NO_CONTENT);
            }
        } else if !repository_signature
            || !same_repo
            || (review_branch.is_none()
                && (!main || !matches!(trigger, "workflow_run" | "workflow_dispatch")))
        {
            return Ok(StatusCode::NO_CONTENT);
        }
        let intake = app.problem_provisioner.publisher_completed(
            repository_id,
            event.installation.map(|installation| installation.0.id),
            provisioning::PublisherRun {
                id: run.id,
                attempt: run.run_attempt,
                workflow: run.workflow_id,
                head,
                event: trigger,
            },
            review_branch,
            skipped,
        );
        // The deadline applies to durable intake; provider validation runs independently.
        let accepted = tokio::time::timeout(Duration::from_secs(8), intake)
            .await
            .map_err(|_| WEBHOOK_UNAVAILABLE)?
            .map_err(|_| WEBHOOK_UNAVAILABLE)?;
        return Ok(if accepted {
            StatusCode::ACCEPTED
        } else {
            StatusCode::NO_CONTENT
        });
    }

    let Some(problem) = ready_repository(&app, repository_id).await? else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let registration = Registration::read(&problem)?;
    if let Some(Object(installation)) = event.installation.as_ref() {
        if registration.installation_id != installation.id.to_string() {
            return Ok(StatusCode::NO_CONTENT);
        }
    }
    let url = registered_repository_url(&problem)?;
    let attempt = receipt::Attempt {
        registration: &registration,
        slug: url.path().trim_start_matches('/'),
        repository: repository_id,
        run: run.id,
        attempt: run.run_attempt,
    };
    if capture_source {
        return tokio::time::timeout(
            Duration::from_secs(6),
            attempt.capture_source(&app, run.workflow_id, run.head_sha.as_deref()),
        )
        .await
        .unwrap_or(Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "workflow_source_capture_timed_out",
        )));
    }
    // The signed payload can rule out unrelated workflows. The verifier
    // still checks the exact run and its source using the installation API.
    let queue = receipt::can_be_proof_workflow(run.path.as_deref(), run.event.as_deref());
    store_attempt(&app, &attempt, run.workflow_id, queue).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct PullEvent {
    action: String,
    repository: Object<GithubId>,
    #[serde(default, deserialize_with = "present_object")]
    installation: Option<Object<GithubId>>,
    number: u64,
    pull_request: Object<PullEventDetails>,
    changes: Option<serde_json::Map<String, Value>>,
}

#[derive(Deserialize)]
struct PullEventDetails {
    merged: bool,
}

// verus-boundary cd6de924b93e2cd5b46a313045ce6cd6338ad7da5ffdfe76979e8322d97d37de Decodes a signed pull notification, calls pull_work_scope, and enqueues one bound topic in MongoDB.
async fn record_pull_event(
    app: &App,
    body: &[u8],
    repository_signature: bool,
) -> Result<StatusCode> {
    let event: PullEvent = parse_event(body)?;
    let scope = policy::pull_work_scope(
        event.action == "closed" && event.pull_request.0.merged,
        matches!(event.action.as_str(), "opened" | "reopened"),
        event.action == "edited",
        event.changes.as_ref().is_some_and(|changes| {
            !changes.is_empty()
                && changes
                    .keys()
                    .all(|key| matches!(key.as_str(), "title" | "body"))
        }),
        event.number,
    );
    let Some(pull) = scope else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let repository = event.repository.0.id;
    if repository == 0
        || event.number == 0
        || (event.installation.is_none() && !repository_signature)
    {
        return Ok(StatusCode::NO_CONTENT);
    }
    let Some(problem) = ready_repository(app, repository).await? else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let registration = Registration::read(&problem)?;
    if event
        .installation
        .is_some_and(|Object(id)| id.id.to_string() != registration.installation_id)
    {
        return Ok(StatusCode::NO_CONTENT);
    }
    pull_work::enqueue(app, &registration, pull).await?;
    Ok(StatusCode::ACCEPTED)
}

// verus-boundary 9dfa96960e52ca772d0ea4029773d7564d17be52107c8e37a23ab3f68c29f454 Reads the stored target registration and requests access reconciliation for its open GitHub pulls.
pub(crate) async fn reconcile_open_proof_pulls(app: &App, problem: &Document) -> Result<()> {
    let registration = Registration::read(problem)?;
    update_pull_access(app, problem, &registration, None).await
}

// verus-boundary 1f057fae2164f36036ce70b60a4903231f5f48ba2f1c0c01a05386f5e2e68f73 Obtains installation access for the registered repository and reconciles the contributor's pull permissions.
async fn update_pull_access(
    app: &App,
    problem: &Document,
    registration: &Registration,
    pulls: Option<&[u64]>,
) -> Result<()> {
    let repository = registration
        .repository_id
        .parse()
        .map_err(|_| BAD_REGISTRY)?;
    let url = registered_repository_url(problem)?;
    let slug = url.path().trim_start_matches('/');
    let access = app
        .problem_provisioner
        .proof_access(&registration.installation_id, repository)
        .await
        .map_err(|_| WEBHOOK_UNAVAILABLE)?;
    let base = receipt::protected_main(&access, slug, repository)
        .await
        .map_err(merge_check_error)?;
    let inbox = app.store.proof_attempts().await?;
    if let Some(first) = registration
        .first_solution(&access, slug, inbox, &base, true, None)
        .await
        .map_err(merge_check_error)?
    {
        if !problem.contains_key("acceptedSolution") {
            if let Err(error) = registration.save_first_solution(app, problem, &first).await {
                tracing::error!(event = "first_solution_save_failed", code = error.1);
            }
        }
        registration
            .close_ineligible_pulls(&access, slug, repository, &first.owner, pulls)
            .await
            .map_err(merge_check_error)?;
    }
    Ok(())
}

// verus-boundary 00a5fade0bca1df868f3be257269cd59bdd11b9f7c16fe1016897f99f6794925 Queries MongoDB for a ready topic matching the GitHub repository ID.
async fn ready_repository(app: &App, repository: u64) -> Result<Option<Document>> {
    let problems = app.store.db.collection::<Document>("proofProblems");
    let mut query = problems::ready();
    query.insert("repository.id", repository.to_string());
    let mut rows = problems.find(query).limit(2).await?;
    let first = rows.try_next().await?;
    if first.is_some() && rows.try_next().await?.is_some() {
        return Err(BAD_REGISTRY);
    }
    Ok(first)
}

// verus-boundary 109b8d9733450b2b1e4501b41123c8a6555abbd0d80bfd5405d957b1446e4136 Reads the registered URL from BSON and validates it using the shared repository URL parser.
fn registered_repository_url(problem: &Document) -> Result<url::Url> {
    let repository = problem
        .get_document("repository")
        .map_err(|_| BAD_REGISTRY)?;
    problems::repository_url(registered_str(repository, "url")?).ok_or(BAD_REGISTRY)
}

// verus-boundary 615941030dc7e0c96b8dde51a99afa8f32b877da634f33ccfaf43de55e531ee4 Persists the signed GitHub workflow identity, receipt deadline and claim state in the MongoDB inbox.
async fn store_attempt(
    app: &App,
    attempt: &receipt::Attempt<'_>,
    workflow: u64,
    queue: bool,
) -> Result<()> {
    let received = DateTime::now();
    let binding = attempt.inbox_binding();
    let mut snapshot = binding.clone();
    snapshot.extend(doc! {
        "workflowId": workflow.to_string(),
        "receivedAt": received,
        "expiresAt": DateTime::from_millis(received.timestamp_millis() + INBOX_RETENTION_MS)
    });
    if queue {
        snapshot.insert("receiptDueAt", received);
    }
    let inbox = app.store.proof_attempts().await?;
    let key = doc! {"_id": attempt.key()};
    let stored = inbox
        .update_one(key.clone(), doc! {"$setOnInsert": snapshot})
        .upsert(true)
        .await?;
    if !queue {
        return Ok(());
    }
    if stored.upserted_id.is_some() {
        app.proof_wakeup.notify_one();
        return Ok(());
    }
    // An in-progress delivery or earlier replay may have created the row.
    // Redelivery can queue a released attempt with verification budget left.
    let mut registered = key;
    registered.extend(binding);
    registered.insert("workflowId", workflow.to_string());
    let mut available = registered.clone();
    available.extend(claimable_receipt());
    available.extend(doc! {
        "receiptDueAt": {"$exists": false},
        "receiptPublished": {"$ne": true},
    });
    let queued = inbox
        .update_one(available, doc! {"$set": {"receiptDueAt": received}})
        .await?;
    if queued.modified_count == 1 {
        app.proof_wakeup.notify_one();
        return Ok(());
    }
    // A concurrent intake or worker may already have queued or checked it.
    // Read the durable state before acknowledging a write that changed nothing.
    registered.extend(doc! {
        "$and": [
            {"$or": [
                {"expiresAt": {"$gt": received}},
                {"verifiedReceipt": {"$exists": true}}
            ]},
            {"$or": [
                {"receiptDueAt": {"$exists": true}},
                {"receiptStatus": {"$in": ["proved", "unverified"]}},
                {"receiptPublished": true},
                {"receiptClaims": {"$gte": RECEIPT_MAX_CLAIMS}}
            ]}
        ]
    });
    if inbox
        .find_one(registered)
        .projection(doc! {"_id": 1})
        .await?
        .is_none()
    {
        return Err(CHANGED);
    }
    Ok(())
}

// verus-boundary 1d74c4661372a3d99ff9e773216814eb3a855cf67d0e9f3e77e81582cc2636ae Starts accepted-solution recovery, GitHub pull-date recovery and the receipt inbox with Tokio.
pub(crate) async fn run_pending(app: &App) {
    if !app.problem_provisioner.configured() {
        std::future::pending::<()>().await;
    }
    let backfill = async {
        if let Err(error) = recover_accepted_solutions(app).await {
            tracing::error!(event = "first_solution_recovery_failed", code = error.1);
        }
    };
    let pr_dates = async {
        loop {
            if let Err(error) =
                recover_pr_attributions(app, "https://api.github.com", DateTime::now()).await
            {
                tracing::error!(event = "pull_attribution_recovery_failed", code = error.1);
            }
            tokio::time::sleep(Duration::from_millis(AUTHOR_RETRY_MS as u64)).await;
        }
    };
    tokio::join!(
        backfill,
        pr_dates,
        run_receipt_inbox(app),
        pull_work::run(app)
    );
}

// verus-boundary 7961570f414f14a0f20f2f72a05d36f42f172d2fa250075b9c4bb22c12cec6c4 Drains MongoDB receipt batches and waits on the scheduler wakeup or deadline between batches.
async fn run_receipt_inbox(app: &App) {
    app.problem_provisioner.migrate_proof_hooks(app).await;
    loop {
        match process_pending(app).await {
            Ok(RECEIPT_BATCH_SIZE) => continue,
            Ok(_) => {}
            Err(error) => {
                tracing::error!(event = "proof_completion_recovery_failed", code = error.1)
            }
        }
        tokio::select! {
            _ = app.proof_wakeup.notified() => {},
            _ = tokio::time::sleep(Duration::from_secs(60)) => {},
        }
    }
}

/// Process one bounded batch of due, signed completions.
// verus-boundary 428b9afe02dd9a3d036a6e377ba215dd493b2304c21416e578eb69148224ed62 Calls the inbox processor using the registered receipt-verification timeout.
pub(crate) async fn process_pending(app: &App) -> Result<usize> {
    process_pending_with_timeout(app, RECEIPT_TIMEOUT).await
}

// verus-boundary e2895be71bc5f7a2430234094bbc3216d5abf57939dd19e3d2d288fd1dfe204c Claims due MongoDB receipts with a lease and bounds each attempt with a Tokio verification deadline.
pub(crate) async fn process_pending_with_timeout(
    app: &App,
    verification_timeout: Duration,
) -> Result<usize> {
    if !app.problem_provisioner.configured() {
        return Ok(0);
    }
    let inbox = receipt_storage(app.store.proof_attempts()).await??;
    let cutoff = DateTime::now();
    for count in 0..RECEIPT_BATCH_SIZE {
        // The due time also serves as the lease. A replica can reclaim it
        // after expiry if verification or cleanup was interrupted.
        let lease = DateTime::from_millis(DateTime::now().timestamp_millis() + RECEIPT_LEASE_MS);
        let mut due = claimable_receipt();
        due.insert("receiptDueAt", doc! {"$lte": cutoff});
        let Some(saved) = receipt_storage(
            inbox
                .find_one_and_update(
                    due,
                    vec![doc! {"$set": {
                        "receiptDueAt": lease,
                        // Charge the claim before any provider or finalization work.
                        "receiptClaims": {"$cond": [
                            {"$or": [
                                {"$ne": [{"$type": "$verifiedReceipt"}, "missing"]},
                                {"$eq": ["$receiptPublished", true]}
                            ]},
                            "$receiptClaims",
                            {"$add": [{"$ifNull": ["$receiptClaims", 0]}, 1]}
                        ]}
                    }}],
                )
                .hint(Hint::Name(store::PROOF_DUE_INDEX.to_owned()))
                .sort(doc! {"receiptDueAt": 1})
                .return_document(ReturnDocument::Before)
                .projection(doc! {"verifiedReceipt": 0}),
        )
        .await??
        else {
            return Ok(count);
        };
        let claim = doc! {"_id": saved.get("_id"), "receiptDueAt": lease};
        let (verification, reset) = provisioning::with_rate_limit(tokio::time::timeout(
            verification_timeout,
            // The timer and task-local quota scope both retain this future. Keep
            // the receipt's full verification state off the worker's stack.
            Box::pin(process_saved(app, &saved, inbox, &claim)),
        ))
        .await;
        let verification = verification.unwrap_or_else(|_| {
            tracing::warn!(event = "proof_completion_verification_timeout");
            Ok(policy::pending_receipt(VERIFICATION_TIMED_OUT))
        });
        let stopped = match (verification, reset) {
            (Ok(outcome), Some(reset)) if outcome.reason.is_some() || outcome.merge_pending => {
                // Keep the signed work and restore the budgets from immediately before
                // this lease. A concurrent replay keeps ownership of its completed result.
                let mut filter = claim.clone();
                filter.insert("mergeStatus", doc! {"$exists":false});
                let mut fields =
                    doc! {"receiptDueAt": DateTime::from_millis(reset.saturating_mul(1000))};
                for counter in ["receiptClaims", "mergeClaims"] {
                    fields.insert(counter, saved.get_i32(counter).unwrap_or_default());
                }
                let mut changes = Document::new();
                if outcome.reason.is_none() {
                    // Verification succeeded. Only the follow-up merge is waiting for GitHub.
                    fields.insert("receiptStatus", outcome.status);
                    fields.insert("receiptPublished", true);
                    changes.insert("$unset", doc! {"receiptReason":""});
                }
                changes.insert("$set", fields);
                receipt_storage(inbox.update_one(filter, changes)).await??;
                None
            }
            (Ok(outcome), _) => {
                let release = !retry_receipt(&saved, lease, outcome);
                let changed =
                    receipt_storage(save_receipt_status(inbox, claim, outcome, release)).await??;
                outcome.reason.filter(|_| changed && release)
            }
            (Err(error), _) if error.0 == CHANGED.0 => {
                let mut unverified = claim;
                unverified.insert("verifiedReceipt", doc! {"$exists": false});
                let result = receipt_storage(
                    inbox.update_one(unverified, doc! {"$unset": {"receiptDueAt": ""}}),
                )
                .await??;
                (result.modified_count != 0).then_some(error.1)
            }
            (Err(error), _) => return Err(error),
        };
        if let Some(reason) = stopped {
            tracing::warn!(
                event = "proof_completion_stopped",
                repository_id = saved.get_str("repositoryId").ok(),
                run_id = saved.get_str("runId").ok(),
                run_attempt = saved.get_i64("runAttempt").ok(),
                reason,
            );
        }
    }
    Ok(RECEIPT_BATCH_SIZE)
}

// verus-boundary bc2a15dcdef9411bfabd75ef960562124ef5cad4cbcebd3529fdc04a3b90fe55 Wraps an external storage future in the registered Tokio timeout and translates deadline expiration.
async fn receipt_storage<F: std::future::IntoFuture>(operation: F) -> Result<F::Output> {
    tokio::time::timeout(RECEIPT_STORAGE_TIMEOUT, operation)
        .await
        .map_err(|_| RECEIPT_STORAGE_TIMED_OUT)
}

// verus-boundary f32285b27915c541ebd1a4c4c5497b7c9e7a91976311784b5c6c8c4820b7ceff Constructs the BSON claim filter for archived receipts or eligible live attempts.
fn claimable_receipt() -> Document {
    doc! {"$or": [
        {"verifiedReceipt": {"$exists": true}},
        {
            "$expr": {"$gt": ["$expiresAt", "$$NOW"]},
            "receiptClaims": {"$not": {"$gte": RECEIPT_MAX_CLAIMS}}
        }
    ]}
}

// verus-boundary 4fd556e9ec73e13173ebf1ad2010444894ca9b4aa5589103521e0d01b74f66fa Decodes claim count and expiry from BSON and submits the observations to the verified retry policy.
fn retry_receipt(saved: &Document, lease: DateTime, outcome: ReceiptStatus) -> bool {
    // The claim returned the counter before incrementing it.
    policy::retry_receipt(
        outcome
            .reason
            .is_some_and(|reason| reason == VERIFICATION_TIMED_OUT || receipt::retryable(reason)),
        saved.get_i32("receiptClaims").unwrap_or_default(),
        RECEIPT_MAX_RETRIES,
        saved
            .get_datetime("expiresAt")
            .is_ok_and(|expires| *expires > lease),
    )
}

#[test]
fn receipt_deadline_respects_retry_budget_and_expiry() {
    let lease = DateTime::from_millis(RECEIPT_LEASE_MS);
    let outcome = policy::pending_receipt(VERIFICATION_TIMED_OUT);
    let mut saved = doc! {
        "expiresAt": DateTime::from_millis(RECEIPT_LEASE_MS + 1),
        "receiptClaims": RECEIPT_MAX_RETRIES - 1,
    };
    assert!(retry_receipt(&saved, lease, outcome));
    saved.insert("receiptClaims", RECEIPT_MAX_RETRIES);
    assert!(!retry_receipt(&saved, lease, outcome));
    saved.remove("receiptClaims");
    saved.insert("expiresAt", lease);
    assert!(!retry_receipt(&saved, lease, outcome));
    saved.remove("expiresAt");
    assert!(!retry_receipt(&saved, lease, outcome));
}

// verus-boundary 6ccfe08c4c81802db70315ab3a4a4a4b390e60096cebd2c6d9b91e71fb332115 Reads a leased MongoDB attempt and its target registration, then processes the bound run.
async fn process_saved(
    app: &App,
    saved: &Document,
    inbox: &Collection<Document>,
    claim: &Document,
) -> Result<ReceiptStatus> {
    let id = |field| {
        saved
            .get_str(field)
            .ok()
            .filter(|id| decimal(id))
            .and_then(|id| id.parse::<u64>().ok())
            .ok_or(CHANGED)
    };
    let repository = id("repositoryId")?;
    let run = id("runId")?;
    let workflow = id("workflowId")?;
    let number = saved
        .get_i64("runAttempt")
        .ok()
        .filter(|attempt| *attempt > 0)
        .ok_or(CHANGED)?;
    let problem = ready_repository(app, repository).await?.ok_or(CHANGED)?;
    let registration = Registration::read(&problem).map_err(|_| CHANGED)?;
    let url = registered_repository_url(&problem).map_err(|_| CHANGED)?;
    let attempt = receipt::Attempt {
        registration: &registration,
        slug: url.path().trim_start_matches('/'),
        repository,
        run,
        attempt: number,
    };
    if saved.get_str("_id").ok() != Some(attempt.key().as_str()) {
        return Err(CHANGED);
    }
    let mut outcome = process(app, &attempt, Some(workflow)).await?;
    if outcome.merge_pending {
        outcome.merge_pending =
            reconcile_merge_status(app, &attempt, &problem, inbox, claim, saved).await?;
    }
    Ok(outcome)
}

// verus-boundary 7260eb5acb218e5cea4e2f20a7254ac0dc9ff106e91239bcccf7ed6856c51e4a Loads the exact MongoDB inbox snapshot and GitHub run, verifies the original receipt and hands it to publication.
async fn process(
    app: &App,
    attempt: &receipt::Attempt<'_>,
    signed_workflow: Option<u64>,
) -> Result<ReceiptStatus> {
    let inbox = app.store.proof_attempts().await?;
    let key = doc! {"_id": attempt.key()};
    let binding = attempt.inbox_binding();
    let check_snapshot = |saved: &Document, workflow: Option<u64>| {
        binding
            .iter()
            .all(|(field, value)| saved.get(field) == Some(value))
            && workflow.is_none_or(|id| saved.get_str("workflowId").ok() == Some(&id.to_string()))
    };
    if let Some(saved) = inbox.find_one(key.clone()).await? {
        if !check_snapshot(&saved, signed_workflow) {
            return Err(CHANGED);
        }
        if let Some(receipt) = saved.get("verifiedReceipt") {
            let receipt = receipt.as_document().ok_or(CHANGED)?;
            let citation = archived_citation(receipt)?;
            let outcome = publish_receipt(app, attempt, citation.clone()).await?;
            if signed_workflow.is_none() {
                let mut update = key;
                update.extend(binding);
                save_receipt_status(inbox, update, outcome, false).await?;
            }
            return Ok(outcome);
        }
        if saved.get_bool("receiptPublished").ok() == Some(true) {
            // The first public citation for a commit can belong to another run.
            let verdict = saved
                .get_str("receiptStatus")
                .ok()
                .and_then(policy::parse_verdict)
                .ok_or(CHANGED)?;
            return Ok(policy::verified_receipt(verdict));
        }
        if saved.get_str("receiptStatus").ok() == Some("proved") {
            // A proved status from before the publication marker needs its own citation.
            let mut legacy = attempt.registration.proof_filter();
            legacy.extend(doc! {
                "problemId": {"$exists": false},
                "runId": attempt.run.to_string(),
                "runAttempt": attempt.attempt,
            });
            if let Some(record) = app
                .store
                .proof_records()
                .await?
                .find_one(verified_proofs(legacy))
                .collation(identifier_collation())
                .await?
            {
                return Ok(policy::verified_receipt(record.verdict));
            }
        }
    }
    let access = match app
        .problem_provisioner
        .proof_access(&attempt.registration.installation_id, attempt.repository)
        .await
    {
        Ok(access) => access,
        Err(error) => {
            let reason = if error.is_transport_unavailable()
                || error.http_status().is_some_and(receipt::temporary_status)
            {
                "installation_read_temporarily_unavailable"
            } else {
                "installation_read_unavailable"
            };
            return Ok(policy::pending_receipt(reason));
        }
    };
    let run = match attempt.fetch_run(&access).await {
        Ok(run) => run,
        Err(reason) => return Ok(policy::pending_receipt(reason)),
    };
    if signed_workflow.is_some_and(|workflow| workflow != run.workflow_id) {
        return Ok(policy::pending_receipt("workflow_id_mismatch"));
    }
    // Publisher replay can recover a missed delivery. Persist only after the
    // installation API supplies the exact successful attempt's identity.
    if signed_workflow.is_none() {
        store_attempt(app, attempt, run.workflow_id, false).await?;
    }
    let Some(saved) = inbox
        .find_one(key.clone())
        .projection(doc! {"verifiedReceipt": 0})
        .await?
    else {
        return Ok(policy::pending_receipt("inbox_attempt_unavailable"));
    };
    if !check_snapshot(&saved, Some(run.workflow_id)) {
        return Err(CHANGED);
    }
    let result = Box::pin(attempt.verify(app, &access, &run, &saved)).await?;
    let outcome = match result {
        Ok((citation, archive)) => {
            let mut snapshot = key.clone();
            snapshot.extend(binding.clone());
            snapshot.insert("workflowId", run.workflow_id.to_string());
            let archive = Binary {
                subtype: mongodb::bson::spec::BinarySubtype::Generic,
                bytes: archive,
            };
            let mut unwritten = snapshot.clone();
            unwritten.extend(doc! {
                "verifiedReceipt": {"$exists": false},
                "expiresAt": {"$gt": DateTime::now()}
            });
            // Keep the original artifact even when its verdict differs from the
            // published decision. Once archived, replay needs no provider access.
            let saved = inbox.update_one(unwritten, vec![
                doc! {"$set": {
                    "verifiedReceipt": {"$literal": {"citation": &citation, "archive": archive}},
                    "receiptDueAt": {"$ifNull": ["$receiptDueAt", DateTime::now()]}
                }},
                doc! {"$unset": "expiresAt"},
            ]).await?;
            if saved.matched_count == 0 {
                snapshot.insert("verifiedReceipt.citation", &citation);
                if inbox
                    .find_one(snapshot)
                    .projection(doc! {"_id": 1})
                    .await?
                    .is_none()
                {
                    return Err(CHANGED);
                }
            } else if signed_workflow.is_none() {
                app.proof_wakeup.notify_one();
            }
            publish_receipt(app, attempt, citation).await?
        }
        Err(reason) => policy::pending_receipt(reason),
    };
    if signed_workflow.is_none() {
        let mut update = key;
        update.extend(binding);
        update.insert("workflowId", run.workflow_id.to_string());
        save_receipt_status(inbox, update, outcome, false).await?;
    }
    Ok(outcome)
}

// verus-boundary 7d5c5b023e9db20ea2f7b44e914ca9295516164dca329cc036513b270d63a58e Persists verified MongoDB evidence, notifies public statistics after a first durable decision, and delivers the resolved ID to Kameo.
async fn publish_receipt(
    app: &App,
    attempt: &receipt::Attempt<'_>,
    mut citation: Document,
) -> Result<ReceiptStatus> {
    let raw = citation.get_str("verdict").map_err(|_| CHANGED)?;
    let same_attempt = citation.get_str("runId").ok() == Some(&attempt.run.to_string())
        && citation.get_i64("runAttempt").ok() == Some(attempt.attempt);
    let verdict = match policy::publication(
        same_attempt,
        receipt::maintenance_verdict(raw).is_some(),
        citation.get_document("topicProof").is_ok(),
        raw == ProofVerdict::Proved.as_str(),
        raw == ProofVerdict::Disproved.as_str(),
    ) {
        policy::Publication::Maintenance => {
            return Ok(ReceiptStatus {
                status: receipt::maintenance_verdict(raw).ok_or(CHANGED)?,
                reason: None,
                merge_pending: true,
            })
        }
        policy::Publication::Proof => ProofVerdict::Proved,
        policy::Publication::Disproof => ProofVerdict::Disproved,
        policy::Publication::Reject => return Err(CHANGED),
    };
    let merge_pending = citation.remove("topicProof").is_some();
    citation.insert("problemId", &attempt.registration.problem_id);
    let settled = app
        .store
        .insert_verified_proof(attempt.registration.proof_filter(), citation)
        .await?;
    crate::live::receipts::changed(app, &attempt.registration.problem_id).await;
    if settled {
        app.public_stats.settled().await;
    }
    let _ = app
        .hot_problems
        .tell(votes::MarkResolved {
            problem_id: attempt.registration.problem_id.clone(),
        })
        .await;
    Ok(ReceiptStatus {
        merge_pending,
        ..policy::verified_receipt(verdict)
    })
}

// verus-boundary b37219aa65b48bd7c5f9781fa6984e3b93d269921b20a3357bb46e369481d99b Reads the verifiedReceipt citation subdocument from the archived MongoDB attempt.
fn archived_citation(record: &Document) -> Result<&Document> {
    let citation = record.get_document("citation").map_err(|_| CHANGED)?;
    let archive = record.get_binary_generic("archive").map_err(|_| CHANGED)?;
    let evidence = citation
        .get_document("receiptEvidence")
        .map_err(|_| CHANGED)?;
    if evidence.get_str("artifactDigest").ok()
        != Some(&format!("sha256:{}", receipt::hash(archive)))
    {
        return Err(CHANGED);
    }
    Ok(citation)
}

// verus-boundary 53ca8da57e4b0f134e0eb89a4668b5580edc8ecd7795a10560c83905c3262dd8 Resolves the observed GitHub merge state against the archived receipt before publishing status.
async fn reconcile_merge_status(
    app: &App,
    attempt: &receipt::Attempt<'_>,
    problem: &Document,
    inbox: &Collection<Document>,
    claim: &Document,
    saved: &Document,
) -> Result<bool> {
    if saved.contains_key("mergeStatus") {
        return Ok(false);
    }
    let Some(row) = receipt_storage(
        inbox
            .find_one_and_update(claim.clone(), doc! {"$inc": {"mergeClaims": 1}})
            .projection(
                doc! {"verifiedReceipt.citation": 1, "mergeClaims": 1, "mergeCommitSha": 1},
            ),
    )
    .await??
    else {
        return Ok(false);
    };
    let attempts = row.get_i32("mergeClaims").unwrap_or_default();
    let citation = row
        .get_document("verifiedReceipt")
        .and_then(|receipt| receipt.get_document("citation"))
        .map_err(|_| CHANGED)?;
    let publish = async {
        let access = app
            .problem_provisioner
            .proof_access(&attempt.registration.installation_id, attempt.repository)
            .await
            .map_err(|error| {
                if error.is_transport_unavailable()
                    || error.http_status().is_some_and(receipt::temporary_status)
                {
                    "installation_read_temporarily_unavailable"
                } else {
                    "installation_read_unavailable"
                }
            })?;
        if (citation.get_str("verdict").ok() != Some(receipt::POLICY_UPGRADE)
            || citation.contains_key("officialTemplateRevision"))
            && attempt
                .slug
                .split_once('/')
                .is_some_and(|(owner, _)| owner == provisioning::repository_owner())
        {
            let landed = land_verified_attempt(app, attempt, problem, &access, citation, false)
                .await
                .map_err(|error| error.1)?;
            return Ok(landed.merge_commit_sha);
        }
        attempt
            .publish_merge_status(app, &access, citation, row.get_str("mergeCommitSha").ok())
            .await
    };
    let outcome = if attempts < RECEIPT_MAX_CLAIMS {
        publish.await
    } else {
        Err("merge_status_retry_exhausted")
    };
    if provisioning::publisher_retry_at().is_some() && outcome.is_err() {
        return Ok(true);
    }
    let update = match outcome {
        Ok(merge) => doc! {"mergeStatus": "success", "mergeCommitSha": merge},
        Err(reason) if receipt::retryable(reason) && attempts < RECEIPT_MAX_RETRIES => {
            return Ok(true)
        }
        Err(reason) => doc! {"mergeStatus": reason},
    };
    receipt_storage(inbox.update_one(claim.clone(), doc! {"$set": update})).await??;
    Ok(false)
}

// verus-boundary a54f5ed7b66cd314068c5ed1c9e06b97cba1ff14631f56f584f0180c06e9a8d2 Writes the processing outcome and lease-bound status to the MongoDB attempt.
async fn save_receipt_status(
    inbox: &Collection<Document>,
    mut update: Document,
    outcome: ReceiptStatus,
    release: bool,
) -> Result<bool> {
    let mut status = doc! {"receiptStatus": outcome.status};
    let mut unset = Document::new();
    if let Some(reason) = outcome.reason {
        // A verification deadline can elapse after the archive is durable.
        // Preserve its publication lease, including archives saved by a replay.
        update.insert("receiptPublished", doc! {"$ne": true});
        update.insert("verifiedReceipt", doc! {"$exists": false});
        status.insert("receiptReason", reason);
    } else {
        status.insert("receiptPublished", true);
        unset.insert("receiptReason", "");
    }
    if !outcome.merge_pending && (release || outcome.reason.is_none()) {
        unset.insert("receiptDueAt", "");
    }
    let mut changes = doc! {"$set": status};
    if !unset.is_empty() {
        changes.insert("$unset", unset);
    }
    Ok(inbox.update_one(update, changes).await?.modified_count != 0)
}

// verus-boundary 45e45b7d82121ade8a2a5bf526d315e36fb91940d5592f320b59bed5caa9be28 Schedules replay by updating the archived MongoDB attempt's due time.
async fn queue_archived_merge_replay(app: &App, attempt: &receipt::Attempt<'_>) -> Result<()> {
    let mut filter = attempt.inbox_binding();
    filter.extend(doc! {
        "_id": attempt.key(),
        "verifiedReceipt.citation.topicProof": {"$exists": true},
        "receiptDueAt": {"$exists": false},
    });
    let inbox = app.store.proof_attempts().await?;
    let update = doc! {
        "$set": {"receiptDueAt": DateTime::now()},
        "$unset": {"mergeStatus": "", "mergeClaims": ""},
    };
    if receipt_storage(inbox.update_one(filter, update))
        .await??
        .modified_count
        == 1
    {
        app.proof_wakeup.notify_one();
    }
    Ok(())
}

// verus-boundary 7c9eda77629530a5df2aeb7ad53c64f1aadc807334b94ab7b3a90e5793a3b996 Authorizes the request, locates the ready MongoDB target and replays the exact archived run under a deadline.
async fn replay_attempt(
    State(app): State<App>,
    headers: HeaderMap,
    Path((identifier, run, attempt)): Path<(String, u64, i64)>,
) -> Result<Json<ReceiptStatus>> {
    auth::publisher(
        &app,
        &headers,
        axum::http::Method::POST,
        &permissions::REVIEW_PROOFS,
    )
    .await?;
    let problem = ready_attempt_problem(&app, &identifier, run, attempt).await?;
    let registration = Registration::read(&problem)?;
    let url = registered_repository_url(&problem)?;
    let attempt = receipt::Attempt {
        registration: &registration,
        slug: url.path().trim_start_matches('/'),
        repository: registration
            .repository_id
            .parse()
            .map_err(|_| BAD_REGISTRY)?,
        run,
        attempt,
    };
    let status = tokio::time::timeout(Duration::from_secs(35), process(&app, &attempt, None))
        .await
        .unwrap_or_else(|_| Ok(policy::pending_receipt(VERIFICATION_TIMED_OUT)))?;
    if status.merge_pending {
        queue_archived_merge_replay(&app, &attempt).await?;
    }
    Ok(Json(status))
}

// verus-boundary 93a41428d29bce7dc2d32c24e8114b9da2402fa2ec0dd37e0a92579eabff1124 Reads the requested ready MongoDB problem after validating the supplied run and attempt.
async fn ready_attempt_problem(
    app: &App,
    identifier: &str,
    run: u64,
    attempt: i64,
) -> Result<Document> {
    if run == 0 || attempt <= 0 {
        return Err(invalid("invalid_proof_attempt"));
    }
    let filter =
        ready_problem_filter(identifier).ok_or_else(|| invalid("invalid_proof_attempt"))?;
    app.store
        .db
        .collection::<Document>("proofProblems")
        .find_one(filter)
        .collation(identifier_collation())
        .await?
        .ok_or(MISSING)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LandedProof {
    merge_commit_sha: String,
}

// verus-boundary 52034a5abd310688c875e52a7b5557d98b9081fab039fdb85c0a449e0443af59 Authorizes the reviewer request and resolves the archived citation and installation before merging.
async fn merge_attempt(
    State(app): State<App>,
    headers: HeaderMap,
    Path((identifier, run, number)): Path<(String, u64, i64)>,
    body: Bytes,
) -> Result<Json<LandedProof>> {
    auth::publisher(
        &app,
        &headers,
        axum::http::Method::POST,
        &permissions::REVIEW_PROOFS,
    )
    .await?;
    if !body.is_empty() {
        return Err(invalid("unexpected_proof_merge_body"));
    }
    let problem = ready_attempt_problem(&app, &identifier, run, number).await?;
    let registration = Registration::read(&problem)?;
    let url = registered_repository_url(&problem)?;
    let attempt = receipt::Attempt {
        registration: &registration,
        slug: url.path().trim_start_matches('/'),
        repository: registration
            .repository_id
            .parse()
            .map_err(|_| BAD_REGISTRY)?,
        run,
        attempt: number,
    };
    if ready_repository(&app, attempt.repository)
        .await?
        .and_then(|row| row.get_object_id("_id").ok())
        != problem.get_object_id("_id").ok()
    {
        return Err(CHANGED);
    }
    let mut archived = attempt.inbox_binding();
    let key = attempt.key();
    archived.insert("_id", &key);
    archived.insert(
        "verifiedReceipt.citation.topicProof",
        doc! {"$type": "object"},
    );
    let inbox = app.store.proof_attempts().await?;
    let row = receipt_storage(inbox.find_one(archived))
        .await??
        .ok_or(MISSING)?;
    let record = row.get_document("verifiedReceipt").map_err(|_| CHANGED)?;
    let citation = archived_citation(record)?;
    let access = app
        .problem_provisioner
        .proof_access(&registration.installation_id, attempt.repository)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "proof_merge_provider_unavailable",
            )
        })?;
    Ok(Json(
        land_verified_attempt(&app, &attempt, &problem, &access, citation, true).await?,
    ))
}

// verus-boundary dd27a4b9628bc45119d52f35add5cab54a7937095c0ad124a42ace6a8a4f3d63 Reads the BSON lock identity and age, then applies the verified replay policy.
fn replayable_merge_lock(
    active: &Document,
    manual: bool,
    lock_matches: bool,
    now_ms: i64,
) -> Option<ObjectId> {
    let id = active.get_object_id("id").ok()?;
    let age_ms = now_ms.saturating_sub(id.timestamp().timestamp_millis());
    policy::may_replay_merge(
        manual,
        lock_matches,
        age_ms >= RECEIPT_LEASE_MS,
        active.contains_key("reportedSha"),
        active.contains_key("replayedAt"),
    )
    .then_some(id)
}

// verus-boundary 0990e3528b69ac209d9f8d134d391ec31c69ff3de7829fae6b1be3be5dac7f7b Acquires a MongoDB merge lock, checks protected GitHub state, sends the guarded merge and records its observed landing.
async fn land_verified_attempt(
    app: &App,
    attempt: &receipt::Attempt<'_>,
    problem: &Document,
    access: &provisioning::ProofAccess<'_>,
    citation: &Document,
    manual: bool,
) -> Result<LandedProof> {
    let registration = attempt.registration;
    let key = attempt.key();
    let verdict = citation.get_str("verdict").map_err(|_| CHANGED)?;
    if (receipt::maintenance_verdict(verdict).is_none() && policy::parse_verdict(verdict).is_none())
        || citation.get_str("runId").ok() != Some(&attempt.run.to_string())
        || citation.get_i64("runAttempt").ok() != Some(attempt.attempt)
    {
        return Err(CHANGED);
    }
    let evidence = attempt
        .merge_evidence(citation)
        .map_err(merge_check_error)?;
    let problems = app.store.problems().await?;
    let mut snapshot = problems::ready();
    snapshot.extend(doc! {
        "_id": problem.get_object_id("_id").map_err(|_| BAD_REGISTRY)?,
        "problemId": &registration.problem_id,
        "repository.id": &registration.repository_id,
        "repository.installationId": &registration.installation_id,
        "target.id": &registration.target_id,
        "target.digest": &registration.target_digest,
        "target.baselineSha": &registration.baseline_sha,
    });
    if verdict == receipt::TITLE_ERRATUM {
        snapshot.insert(
            "signedTitleErratum",
            citation.get_document("titleErratum").map_err(|_| CHANGED)?,
        );
    }
    let current = receipt_storage(
        problems
            .find_one(snapshot.clone())
            .projection(doc! {"proofMerge": 1}),
    )
    .await??
    .ok_or(CHANGED)?;
    let active = current.get_document("proofMerge").ok();
    if active.is_some_and(|active| active.get_str("attemptKey").ok() != Some(key.as_str())) {
        return Err(MERGE_LOCKED);
    }
    let readback_error = |error| {
        if active.is_some() {
            MERGE_UNKNOWN
        } else {
            merge_check_error(error)
        }
    };
    let pull = attempt
        .fetch_pull(access, evidence.number)
        .await
        .map_err(readback_error)?;
    let landed = attempt
        .landed_merge(access, &evidence, &pull, None)
        .await
        .map_err(readback_error)?;
    let lock_matches = active.is_some_and(|lock| {
        lock.get_str("base").ok() == Some(evidence.base.as_str())
            && lock.get_str("head").ok() == Some(evidence.head.as_str())
            && lock
                .get_str("reportedSha")
                .ok()
                .is_none_or(|reported| Some(reported) == landed.as_deref())
    });
    let replay = match policy::recover_merge(landed.is_some(), active.is_some(), lock_matches) {
        policy::MergeRecovery::Confirm => {
            let merge_commit_sha = landed.ok_or(MERGE_UNKNOWN)?;
            confirm_proof_landing(
                problems,
                snapshot,
                active
                    .map(|lock| lock.get_object_id("id"))
                    .transpose()
                    .map_err(|_| CHANGED)?,
                citation,
                &merge_commit_sha,
            )
            .await?;
            return attempt
                .record_landing(app, problem, access, &evidence, citation, merge_commit_sha)
                .await;
        }
        policy::MergeRecovery::Unknown => Some(
            active
                .and_then(|lock| {
                    replayable_merge_lock(
                        lock,
                        manual && landed.is_none(),
                        lock_matches,
                        DateTime::now().timestamp_millis(),
                    )
                })
                .ok_or_else(|| {
                    tracing::warn!(
                        event = "proof_merge_replay_unavailable",
                        problem_id = %registration.problem_id,
                        run_id = attempt.run,
                        run_attempt = attempt.attempt,
                    );
                    MERGE_UNKNOWN
                })?,
        ),
        policy::MergeRecovery::Prepare => None,
    };
    // Complete provider preflight before claiming the one outstanding merge write.
    // The strict base rule and the head SHA on the PUT still bind the prepared request.
    let checked = attempt
        .current_merge_candidate(
            app,
            access,
            &evidence,
            &pull,
            receipt::maintenance_verdict(verdict).is_some(),
        )
        .await
        .map_err(merge_check_error)?;
    let request = attempt
        .prepare_merge(
            access,
            &evidence,
            verdict == receipt::POLICY_UPGRADE && citation.contains_key("officialTemplateRevision"),
        )
        .await
        .map_err(merge_check_error)?;
    let lock = ObjectId::new();
    let mut claim = snapshot.clone();
    let replacement = if let Some(previous) = replay {
        // Rotate the lock identity. The original caller can no longer release
        // or write a reported SHA into the lock owned by this replay.
        claim.extend(doc! {
            "proofMerge.id": previous,
            "proofMerge.attemptKey": &key,
            "proofMerge.base": &evidence.base,
            "proofMerge.head": &evidence.head,
            "proofMerge.reportedSha": {"$exists": false},
            "proofMerge.replayedAt": {"$exists": false},
        });
        doc! {"$set": {
            "proofMerge.id": lock,
            "proofMerge.replayedAt": DateTime::now(),
        }}
    } else {
        claim.insert("proofMerge", doc! {"$exists": false});
        doc! {"$set": {"proofMerge": {
            "id": lock,
            "attemptKey": &key,
            "base": &evidence.base,
            "head": &evidence.head,
        }}}
    };
    if receipt_storage(problems.update_one(claim, replacement))
        .await??
        .matched_count
        != 1
    {
        return Err(MERGE_LOCKED);
    }
    if replay.is_some() {
        tracing::info!(
            event = "proof_merge_replay_claimed",
            problem_id = %registration.problem_id,
            run_id = attempt.run,
            run_attempt = attempt.attempt,
        );
    }
    let result = receipt::send_merge(request).await;
    let (expected, rejection) = match result {
        receipt::MergeRequest::Rejected(reason) if replay.is_none() => {
            release_proof_merge(problems, snapshot, lock).await?;
            return Err(merge_check_error(reason));
        }
        // A replay rejection does not settle the original uncertain request.
        // Read back both before changing the lock or assigning credit.
        receipt::MergeRequest::Rejected(reason) => (None, Some(reason)),
        receipt::MergeRequest::Reported(commit) => {
            let mut active = snapshot.clone();
            active.insert("proofMerge.id", lock);
            receipt_storage(
                problems.update_one(active, doc! {"$set": {"proofMerge.reportedSha": &commit}}),
            )
            .await??;
            (Some(commit), None)
        }
        receipt::MergeRequest::Unknown => (None, None),
    };
    let final_pull = attempt
        .fetch_pull(access, evidence.number)
        .await
        .map_err(|_| MERGE_UNKNOWN)?;
    let merge_commit_sha = attempt
        .landed_merge(access, &evidence, &final_pull, Some(checked))
        .await
        .map_err(|_| MERGE_UNKNOWN)?
        .ok_or_else(|| rejection.map_or(MERGE_UNKNOWN, merge_check_error))?;
    if expected
        .as_ref()
        .is_some_and(|expected| expected != &merge_commit_sha)
    {
        return Err(MERGE_UNKNOWN);
    }
    confirm_proof_landing(problems, snapshot, Some(lock), citation, &merge_commit_sha).await?;
    attempt
        .record_landing(app, problem, access, &evidence, citation, merge_commit_sha)
        .await
}

/// Publish a checked manuscript in the same write that releases its merge claim.
// verus-boundary f965a0661637a1688f130573ee238541ecc58e43d67f04e8a18fae2a2069901d Atomically publishes the read-back GitHub merge and releases its matching MongoDB claim.
async fn confirm_proof_landing(
    problems: &Collection<Document>,
    mut snapshot: Document,
    lock: Option<ObjectId>,
    citation: &Document,
    merge: &str,
) -> Result<()> {
    if citation.get_str("verdict").ok() != Some(receipt::TITLE_ERRATUM) {
        if let Some(id) = lock {
            release_proof_merge(problems, snapshot, id).await?;
        }
        return Ok(());
    }
    let signed = citation.get_document("titleErratum").map_err(|_| CHANGED)?;
    let mut landed = signed.clone();
    landed.insert("mergeSha", merge);
    // Concurrent readbacks either confirm the same landing or preserve the
    // outstanding claim. A replacement signature cannot publish this receipt.
    let mut already = snapshot.clone();
    already.insert("titleErratum", &landed);
    if let Some(id) = lock {
        snapshot.insert("proofMerge.id", id);
    } else {
        snapshot.insert("proofMerge", doc! {"$exists": false});
    }
    let update = doc! {"$set": {"titleErratum": &landed}, "$unset": {"proofMerge": ""}};
    if receipt_storage(problems.update_one(snapshot, update))
        .await??
        .matched_count
        == 0
        && receipt_storage(problems.find_one(already).projection(doc! {"_id": 1}))
            .await??
            .is_none()
    {
        return Err(CHANGED);
    }
    Ok(())
}

// verus-boundary a127f9df25bb24b4eb90135e7bb3fc2f00defbda23fb42e06d53fd2b5311b4ab Unsets the MongoDB merge lock using both the original snapshot binding and lock object ID.
async fn release_proof_merge(
    problems: &Collection<Document>,
    mut snapshot: Document,
    lock: ObjectId,
) -> Result<()> {
    snapshot.insert("proofMerge.id", lock);
    receipt_storage(problems.update_one(snapshot, doc! {"$unset": {"proofMerge": ""}})).await??;
    Ok(())
}

// verus-boundary 96a681b20da5b1f747a9dd14dc0bc723c25420427f54092c5957b8cab3112d90 Maps merge_unavailable to the HTTP status while retaining the original provider reason.
fn merge_check_error(reason: &'static str) -> ApiError {
    let status = if policy::merge_unavailable(reason) {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::CONFLICT
    };
    ApiError(status, reason)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProofRecord {
    trureturing_revision: Option<String>,
    pub(crate) verdict: ProofVerdict,
    pub(crate) proof_sha: String,
    run_id: Option<String>,
    run_attempt: Option<i64>,
    run_url: Option<String>,
    pull_request_number: Option<String>,
    #[serde(default, deserialize_with = "optional_pr_time")]
    pull_request_created_at: Option<String>,
    #[serde(default, deserialize_with = "optional_attribution")]
    author: Option<ProofAuthor>,
    // Evidence pages cite it. A record without a well-formed report keeps its other fields.
    #[serde(
        default,
        deserialize_with = "optional_attribution",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) library_use: Option<LibraryUse>,
}

/// What the checked proof took from the prepared libraries, as its verified receipt reports it.
#[derive(Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub(crate) struct LibraryUse {
    /// Imported libraries at the exact revisions the proof was compiled with.
    libraries: Vec<LibraryPin>,
    /// Library declarations the proof references directly, sorted. The checker lists at most 64.
    declarations: Vec<LibraryDeclaration>,
    /// Number of referenced declarations, including any beyond the listed ones.
    total: u32,
    /// False when the checker's bounded inspection stopped before reading every local constant.
    complete: bool,
}

#[derive(Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub(crate) struct LibraryPin {
    name: String,
    revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub(crate) struct LibraryDeclaration {
    library: String,
    module: String,
    name: String,
}

#[derive(Deserialize)]
pub(crate) struct AcceptedProofRow {
    #[serde(rename = "_id")]
    id: ObjectId,
    #[serde(flatten)]
    record: ProofRecord,
}

impl AcceptedProofRow {
    // verus-boundary a5798f8e32e5e93f51b86714419cb717d2002b80bd6aecc007e0b2a5841aaff2 Serializes the accepted proof into its public citation, repository links and verification timestamp.
    pub(crate) fn into_inscription(self, repository: &url::Url) -> ProofInscription {
        let proof = self.record.public(repository.as_str());
        ProofInscription {
            verdict: proof.verdict,
            proof_sha: proof.proof_sha,
            commit_url: proof.proof_url,
            citation: proof.citation,
            verified_at: verified_at(self.id),
        }
    }
}

// verus-boundary 3215da1623b99a7c1c13b684deeb22ce46e8f057d6429c7c4e742fd88dbc2d78 Converts the MongoDB ObjectId timestamp into its public UTC representation.
pub(crate) fn verified_at(id: ObjectId) -> String {
    let timestamp =
        time::OffsetDateTime::from_unix_timestamp(id.timestamp().timestamp_millis() / 1000)
            .expect("ObjectId's u32 timestamp fits OffsetDateTime");
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        timestamp.date(),
        timestamp.hour(),
        timestamp.minute(),
        timestamp.second()
    )
}

// Attribution is enriched independently of the receipt and may be absent.
// verus-boundary 3aef28dafeb9beb6fc41f5584aa82be0d64fa3a7a287e6432e8ee8d377947e75 Deserializes optional historical BSON attribution using MongoDB's typed decoder.
fn optional_attribution<'de, D, T>(input: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Bson::deserialize(input)?;
    Ok(mongodb::bson::deserialize_from_bson(value).ok())
}

// PR creation time is optional display metadata in both provider responses and old records.
// verus-boundary 1a8576a6d1dd04291dfa010b443a2a46f90dd020358a9877f4f8f843ec7eb9ac Decodes an optional provider timestamp and normalizes RFC3339 with BSON DateTime.
pub(crate) fn optional_pr_time<'de, D>(input: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<String> = optional_attribution(input)?;
    Ok(value
        .and_then(|raw| DateTime::parse_rfc3339_str(raw).ok())
        .and_then(|time| time.try_to_rfc3339_string().ok()))
}

#[derive(Clone, Deserialize, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProofAuthor {
    pub(crate) github_id: String,
    pub(crate) login: String,
}

#[derive(Deserialize)]
struct GithubPull {
    number: u64,
    #[serde(default, deserialize_with = "optional_pr_time")]
    created_at: Option<String>,
    base: GithubPullBase,
    user: Option<GithubUser>,
}

#[derive(Deserialize)]
struct GithubPullBase {
    repo: GithubId,
}

#[derive(Deserialize)]
struct GithubUser {
    id: u64,
    login: String,
}

// verus-boundary ff50bd669e594893a1ad1d81dbfcf5b802b1251b7c8d984798f484385eb90732 Retrieves and deserializes a GitHub pull, checking its repository ID and requested pull number.
async fn checked_pull(
    http: &reqwest::Client,
    endpoint: &str,
    repository_id: &str,
    pull_request_number: &str,
) -> std::result::Result<Option<GithubPull>, (reqwest::Error, Option<i64>)> {
    let response = http
        .get(endpoint)
        .header("User-Agent", "lean4human")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .map_err(|e| (e, None))?;
    let seconds = |header: &str| {
        response
            .headers()
            .get(header)?
            .to_str()
            .ok()?
            .parse::<i64>()
            .ok()
    };
    let now = DateTime::now().timestamp_millis().div_euclid(1000);
    let retry_at = crate::publication_policy::quota_deadline(
        now,
        seconds("retry-after"),
        seconds("x-ratelimit-remaining") == Some(0),
        seconds("x-ratelimit-reset"),
    );
    let pull: GithubPull = response
        .error_for_status()
        .map_err(|e| (e, retry_at))?
        .json()
        .await
        .map_err(|e| (e, None))?;
    Ok(policy::attribution_source(
        repository_id.parse().ok(),
        pull_request_number.parse().ok(),
        pull.base.repo.id,
        pull.number,
    )
    .then_some(pull))
}

impl GithubPull {
    // verus-boundary 252b0c65b5fd659ee9270bf70ba5d5346bff8c2e73626cf1a4a36e4153cd4a34 Extracts a positive public GitHub user ID, login and creation timestamp from the decoded pull.
    fn attribution(&self) -> Option<ProofAuthor> {
        let user = self.user.as_ref()?;
        (user.id > 0 && !user.login.is_empty()).then(|| ProofAuthor {
            github_id: user.id.to_string(),
            login: user.login.clone(),
        })
    }
}

// verus-boundary 57c6584c54cec403170a1fb31587f153b8e09421a0c1b22ce91d0dfc6ea518c0 Claims the one shared public-IP request window in MongoDB and selects a bounded group of verified PR identities with missing fields.
async fn recover_pr_attributions(app: &App, api_origin: &str, now: DateTime) -> Result<()> {
    let records = app.store.proof_records().await?;
    let window = app.store.durable_collection("proofAttributionRecovery");
    let retry_at = DateTime::from_millis(policy::attribution_retry_at(
        now.timestamp_millis(),
        AUTHOR_RETRY_MS,
    ));
    let claim = window
        .update_one(
            doc! {"_id":"public-pulls", "$or":[{"retryAt":null},{"retryAt":{"$lte":now}}]},
            doc! {"$set":{"retryAt":retry_at}},
        )
        .upsert(true)
        .await;
    match claim {
        Err(e) if store::duplicate_key(&e) => return Ok(()),
        other => {
            other?;
        }
    }
    let missing = verified_proofs(doc! {"$or":[{"author":null},{"pullRequestCreatedAt":null}]});
    let mut pairs = records.aggregate([
        doc! {"$match":&missing},
        doc! {"$group":{"_id":{"repositoryId":"$repositoryId","pullRequestNumber":"$pullRequestNumber"},
            "retryAt":{"$max":"$authorRetryAt"}}},
        doc! {"$match":{"$or":[{"retryAt":null},{"retryAt":{"$lte":now}}]}},
        doc! {"$sort":{"retryAt":1,"_id":1}}, doc! {"$limit":8},
    ]).await?;
    while let Some(row) = pairs.try_next().await? {
        // A paused process can wake after its original public-IP window has expired.
        if DateTime::now() >= retry_at {
            break;
        }
        let pair = row.get_document("_id").map_err(|_| BAD_REGISTRY)?;
        let repository = pair.get_str("repositoryId").map_err(|_| BAD_REGISTRY)?;
        let number = pair
            .get_str("pullRequestNumber")
            .map_err(|_| BAD_REGISTRY)?;
        if !decimal(repository) || !decimal(number) {
            continue;
        }
        let mut filter = missing.clone();
        filter.extend(pair.clone());
        if records
            .update_many(filter.clone(), doc! {"$max":{"authorRetryAt":retry_at}})
            .await?
            .matched_count
            == 0
        {
            continue;
        }
        let endpoint = format!("{api_origin}/repositories/{repository}/pulls/{number}");
        match checked_pull(&app.http, &endpoint, repository, number).await {
            Ok(Some(pull)) => save_pr_attribution(app, filter, pull).await?,
            Ok(None) => {}
            Err((e, deadline)) => {
                tracing::warn!(
                    event = "pull_attribution_lookup_failed",
                    upstream_status = e.status().map(|s| s.as_u16())
                );
                if matches!(
                    e.status(),
                    Some(StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS)
                ) {
                    let until = deadline
                        .map(|s| s.saturating_mul(1000))
                        .unwrap_or_else(|| now.timestamp_millis().saturating_add(3_600_000));
                    window
                        .update_one(
                            doc! {"_id":"public-pulls"},
                            doc! {"$max":{"retryAt":DateTime::from_millis(until)}},
                        )
                        .await?;
                    break;
                }
            }
        }
    }
    Ok(())
}

// verus-boundary a322913f2dcedabc8889fdb3c71143673b06cd9e68e54d8ce7ba8fe1a5dc49a4 Fills only missing fields of the exact verified receipts, repairs the public catalog, and signals affected accepted-solution consumers.
async fn save_pr_attribution(app: &App, mut filter: Document, pull: GithubPull) -> Result<()> {
    let mut fields = Document::new();
    if let Some(author) = pull.attribution() {
        fields.insert(
            "author",
            serialize_to_document(&author).map_err(|_| BAD_REGISTRY)?,
        );
    }
    if let Some(date) = pull.created_at {
        fields.insert("pullRequestCreatedAt", date);
    }
    if fields.is_empty() {
        return Ok(());
    }
    let marker = ObjectId::new();
    let mut set = doc! {"catalogAttributionPending":marker};
    let mut absent = Vec::new();
    for (name, value) in &fields {
        absent.push(doc! {name:null});
        set.insert(
            name,
            doc! {"$ifNull":[format!("${name}"),{"$literal":value}]},
        );
    }
    filter.insert("$or", absent);
    let records = app.store.proof_records().await?;
    records.update_many(filter, vec![doc! {"$set":set},
        doc! {"$set":{"authorRetryAt":{"$cond":[{"$and":[{"$ne":[{"$ifNull":["$author",null]},null]},
            {"$ne":[{"$ifNull":["$pullRequestCreatedAt",null]},null]}]},"$$REMOVE","$authorRetryAt"]}}}
    ]).await?;
    let selected = doc! {"catalogAttributionPending":marker};
    let ids = records.distinct("_id", selected.clone()).await?;
    problems::public_evidence::repair_attributions(&app.store, selected).await?;
    let mut accepted = app
        .store
        .problems()
        .await?
        .find(doc! {"acceptedSolution.proofId":{"$in":ids}})
        .projection(doc! {"problemId":1})
        .await?;
    let mut changed = false;
    while let Some(problem) = accepted.try_next().await? {
        honors_projection::changed(app, problem.get_str("problemId").map_err(|_| BAD_REGISTRY)?)
            .await;
        changed = true;
    }
    if changed {
        app.public_stats
            .changed(crate::stats_redis::FeedKind::Ledger)
            .await;
    }
    Ok(())
}

#[derive(Deserialize)]
struct HistoryQuery {
    after: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct History {
    status: problems::ProofStatus,
    proofs: Vec<PublicProof>,
    next_cursor: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublicProof {
    verdict: ProofVerdict,
    pub(crate) proof_sha: String,
    pub(crate) proof_url: String,
    #[serde(flatten)]
    pub(crate) citation: ProofCitation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) library_use: Option<LibraryUse>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProofInscription {
    verdict: ProofVerdict,
    proof_sha: String,
    commit_url: String,
    #[serde(flatten)]
    citation: ProofCitation,
    /// UTC verification time from the accepted proof receipt's ObjectId.
    #[schema(format = DateTime)]
    verified_at: String,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProofCitation {
    #[serde(skip_serializing_if = "Option::is_none")]
    trureturing_revision: Option<String>,
    run_id: Option<String>,
    run_attempt: Option<i64>,
    run_url: Option<String>,
    pull_request_number: Option<String>,
    pull_request_url: Option<String>,
    /// GitHub creation time of the associated PR, when present in its metadata.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pull_request_created_at: Option<String>,
    author: Option<ProofAuthor>,
}

impl ProofRecord {
    // verus-boundary da3984e8ff1bc26021ae413b04a48e64190d6ad62b8b0d17523979c95b090b1d Formats the public GitHub run URL and validates stored legacy URL components with the verified decimal parser.
    pub(crate) fn run_url(&self, repository_url: &str) -> Option<String> {
        let prefix = format!("{repository_url}/actions/runs/");
        match (self.run_id.as_deref(), self.run_attempt) {
            (Some(id), Some(attempt)) if decimal(id) && attempt > 0 => {
                return Some(format!("{prefix}{id}/attempts/{attempt}"));
            }
            (None, None) => {}
            _ => return None,
        }
        let url = self.run_url.as_deref()?;
        let suffix = url.strip_prefix(&prefix)?;
        let valid = match suffix.split_once("/attempts/") {
            Some((id, attempt)) => decimal(id) && decimal(attempt),
            None => decimal(suffix),
        };
        valid.then(|| url.to_owned())
    }

    // verus-boundary 74e5c0003878e170396e4377bb8801c4df117f23c27ae30ab9c628742e841c09 Encodes the canonical commit, pull and run URLs and supported optional metadata into the public proof response.
    pub(crate) fn public(self, repository_url: &str) -> PublicProof {
        let run_url = self.run_url(repository_url);
        PublicProof {
            verdict: self.verdict,
            proof_url: format!("{repository_url}/commit/{}", self.proof_sha),
            proof_sha: self.proof_sha,
            citation: ProofCitation {
                trureturing_revision: self.trureturing_revision,
                run_url,
                pull_request_url: self
                    .pull_request_number
                    .as_deref()
                    .filter(|number| decimal(number))
                    .map(|number| format!("{repository_url}/pull/{number}")),
                pull_request_created_at: self.pull_request_created_at,
                run_id: self.run_id,
                run_attempt: self.run_attempt,
                pull_request_number: self.pull_request_number,
                author: self
                    .author
                    .filter(|author| decimal(&author.github_id) && !author.login.is_empty()),
            },
            library_use: self.library_use,
        }
    }
}

// verus-boundary 6ef8ffe8d4af455977fbba2907237475ea96436df74f31faaac3ae158872a907 Builds a MongoDB filter from the registered problem identifier and ready state.
fn ready_problem_filter(identifier: &str) -> Option<Document> {
    let mut filter = problems::ready();
    filter.extend(problems::problem_identifier_filter(identifier)?);
    Some(filter)
}

// verus-boundary c02a95700716d5199406a9af3b38b30c047ce8ea90b34dac3040355a8edf976c Supplies the registered MongoDB collation for problem identifier lookups.
fn identifier_collation() -> Collation {
    Collation::builder().locale("simple").build()
}

// verus-boundary bba8d889a13938db25e48284966e7f7139d5070e3a6a0af2437fe93be9b58cc7 Queries a page of verified MongoDB receipts with the locally persisted author and PR time.
async fn history(
    State(app): State<App>,
    Path(identifier): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<History>> {
    let mut filter = problems::published_evidence();
    filter.extend(problems::problem_identifier_filter(&identifier).ok_or(MISSING)?);
    if query.after.as_deref().is_some_and(|value| !sha(value)) {
        return Err(invalid("invalid_proof_cursor"));
    }

    let problem = app
        .public_problems
        .evidence_collection(&app.store)
        .await?
        .find_one(filter)
        .collation(identifier_collation())
        .await?
        .ok_or(MISSING)?;
    let status_key = problem
        .get_document("publicEvidence")
        .and_then(|evidence| evidence.get_str("status"))
        .map_err(|_| BAD_REGISTRY)?;
    let verdict = policy::parse_verdict(status_key);
    let status = problems::ProofStatus::from(verdict);
    if verdict.is_none() {
        return Ok(Json(History {
            status,
            proofs: Vec::new(),
            next_cursor: None,
        }));
    }
    let registration = Registration::read(&problem)?;
    let repository_url = registered_repository_url(&problem)?;
    let records = app.store.proof_records().await?;
    let mut page_filter = verified_proofs(registered_proofs(
        registration.proof_filter(),
        &registration.problem_id,
    ));
    if let Some(after) = &query.after {
        page_filter.insert("proofSha", doc! {"$gt": after});
    }
    // A page holds up to 50 proofs. Their library reports are served 20 at a time by the detail pages.
    let mut proofs: Vec<ProofRecord> = records
        .find(page_filter)
        .projection(doc! {"libraryUse": 0})
        .collation(identifier_collation())
        .sort(doc! {"proofSha": 1})
        .limit(PAGE_SIZE as i64 + 1)
        .await?
        .try_collect()
        .await?;
    let next_cursor = crate::pagination::retain_page(&mut proofs, PAGE_SIZE)
        .map(|last| proofs[last].proof_sha.clone());

    Ok(Json(History {
        status,
        proofs: proofs
            .into_iter()
            .map(|proof| proof.public(repository_url.as_str()))
            .collect(),
        next_cursor,
    }))
}

// verus-boundary b7d317b98a95e2ad7d4aec95777b1c967a31845f1e6a67ca86d0389f7efd3de6 Registers the GitHub webhook and public proof, replay, merge and reconciliation endpoints in Axum.
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/github/webhook",
            post(webhook).layer(DefaultBodyLimit::max(MAX_WORKFLOW_BODY)),
        )
        .route("/api/v1/problems/{problemId}/proofs", get(history))
        .route(
            "/api/v1/admin/problems/{problemId}/accepted-solution/reconcile",
            post(acceptance::reconcile),
        )
        .route(
            "/api/v1/admin/problems/{problemId}/proof-attempts/{run}/{attempt}/replay",
            post(replay_attempt),
        )
        .route(
            "/api/v1/admin/problems/{problemId}/proof-attempts/{run}/{attempt}/merge",
            post(merge_attempt),
        )
}

#[cfg(test)]
#[path = "../tests/proofs.rs"]
mod tests;

// Flat reads keep verification and joins local to the API. The evidence
// projection carries the same verification inputs as verified_proofs.
// verus-boundary 90159c1db383829e9c1abdffe84d134633060b679e55b56c0d614abe1a5f5fbd Declares the MongoDB projection of identity, author, run and receipt evidence fields.
pub(crate) fn receipt_projection() -> Document {
    doc! {
        "_id": 1, "author.githubId": 1, "author.login": 1, "verdict": 1,
        "proofSha": 1, "pullRequestNumber": 1, "pullRequestCreatedAt": 1,
        "runId": 1, "runAttempt": 1, "runUrl": 1, "trureturingRevision": 1,
        "repositoryId": 1, "installationId": 1, "targetId": 1, "targetDigest": 1,
        "baselineSha": 1, "problemId": 1,
        "receiptEvidence.workflowKind": 1, "receiptEvidence.workflowRevision": 1,
        "receiptEvidence.checkerRevision": 1, "receiptEvidence.checkSuiteNodeId": 1,
        "receiptEvidence.artifactId": 1, "receiptEvidence.artifactDigest": 1,
        "receiptEvidence.inputDigest": 1, "receiptEvidence.kernelLogSha256": 1,
    }
}

// verus-boundary ce3abe33d28ef3581f0ed3ae6fc9a7f6a416e18c95799cb4d8b3da414372d533 Reads the projected MongoDB rows with majority read concern and the catalog operation timeout.
pub(crate) async fn flat_find(
    collection: &Collection<Document>,
    filter: Document,
    projection: Document,
) -> Result<Vec<Document>> {
    Ok(collection
        .find(filter)
        .projection(projection)
        .read_concern(mongodb::options::ReadConcern::majority())
        .max_time(problems::MAX_TIME)
        .await?
        .try_collect()
        .await?)
}

// verus-boundary 376863932a02bd88726ca6da0b95f1a60e26d1dca97d7f8bddde50b4e298f856 Reports the presence and nonemptiness of a named BSON string field.
fn str_field(row: &Document, key: &str) -> Option<bool> {
    row.get_str(key).ok().map(|s| !s.is_empty())
}

// verus-boundary f88f8981b43d7b5320cc7303b387b0f76f76f45c145090030f02a48a1ac152ca Decodes the stored workflow kind, checker, optional upstream and digest fields for trusted_workflow, receipt_upstream and receipt_evidence.
fn valid_evidence(row: &Document) -> bool {
    let Ok(evidence) = row.get_document("receiptEvidence") else {
        return false;
    };
    let Ok(workflow) = evidence.get_str("workflowRevision") else {
        return false;
    };
    let Ok(checker) = evidence.get_str("checkerRevision") else {
        return false;
    };
    let checker_policy = provisioning::PAPER_POLICIES
        .iter()
        .find(|policy| policy.checker == checker);
    let kind = evidence.get("workflowKind");
    let trusted = policy::trusted_workflow(
        kind.is_none(),
        kind.and_then(Bson::as_str) == Some(receipt::TOPIC_SOURCE),
        receipt::ACCEPTED_REVISIONS.contains(&workflow),
        checker == receipt::CHECKER,
        sha(workflow),
        checker_policy.is_some(),
    );
    let revision = row.get("trureturingRevision");
    let upstream = policy::receipt_upstream(
        revision.is_none(),
        revision
            .and_then(Bson::as_str)
            .is_some_and(|s| s.len() == 40 && sha(s)),
        checker_policy.is_some_and(|policy| policy.resolve_upstream),
    );
    let sha256 = |value: &str| value.len() == 64 && sha(value);
    policy::receipt_evidence(
        trusted,
        upstream,
        str_field(evidence, "checkSuiteNodeId") == Some(true),
        evidence.get_str("artifactId").is_ok_and(receipt_id),
        evidence
            .get_str("artifactDigest")
            .ok()
            .and_then(|digest| digest.strip_prefix("sha256:"))
            .is_some_and(sha256),
        ["inputDigest", "kernelLogSha256"]
            .into_iter()
            .all(|key| evidence.get_str(key).is_ok_and(sha256)),
    )
}

// Receipt IDs follow the archived schema. Public author IDs additionally
// need to fit u64, since the public ranking and URL use numeric IDs.
// verus-boundary 3eb77ab5f44924233a2a6250e51463630524b5a4bef9cf07562280304b4668a1 Forwards the archive's string ID to the verified archived evidence identifier parser.
fn receipt_id(value: &str) -> bool {
    policy::evidence_id(policy::EvidenceId::Archived, value)
}

// verus-boundary 733448fbe988dcc0d1c590380102404a00b5ee5881a8066ddb12ca2e96031e83 Decodes mixed historical BSON integer types, citation and evidence, using the verified verdict and ID parsers.
fn verified_row(row: &Document) -> Option<AcceptedProofRow> {
    let id = row.get_object_id("_id").ok()?;
    let verdict = policy::parse_verdict(row.get_str("verdict").ok()?)?;
    let proof_sha = row.get_str("proofSha").ok()?;
    let run_attempt = match row.get("runAttempt") {
        Some(Bson::Int32(attempt)) => i64::from(*attempt),
        Some(Bson::Int64(attempt)) => *attempt,
        _ => return None,
    };
    if run_attempt < 1
        || !sha(proof_sha)
        || !row.get_str("baselineSha").is_ok_and(sha)
        || !row
            .get_str("targetDigest")
            .is_ok_and(|v| v.len() == 64 && sha(v))
        || str_field(row, "targetId") != Some(true)
        || ![
            "installationId",
            "repositoryId",
            "runId",
            "pullRequestNumber",
        ]
        .into_iter()
        .all(|key| row.get_str(key).is_ok_and(receipt_id))
        || !matches!(row.get("runUrl"), None | Some(Bson::String(_) | Bson::Null))
        || !valid_evidence(row)
    {
        return None;
    }
    let author = row.get_document("author").ok().and_then(|author| {
        Some(ProofAuthor {
            github_id: author.get_str("githubId").ok()?.to_owned(),
            login: author.get_str("login").ok()?.to_owned(),
        })
    });
    let text = |key| row.get_str(key).ok().map(str::to_owned);
    let pull_request_created_at = row
        .get_str("pullRequestCreatedAt")
        .ok()
        .and_then(|value| DateTime::parse_rfc3339_str(value).ok())
        .and_then(|time| time.try_to_rfc3339_string().ok());
    Some(AcceptedProofRow {
        id,
        record: ProofRecord {
            trureturing_revision: text("trureturingRevision"),
            verdict,
            proof_sha: proof_sha.to_owned(),
            run_id: text("runId"),
            run_attempt: Some(run_attempt),
            run_url: text("runUrl"),
            pull_request_number: text("pullRequestNumber"),
            pull_request_created_at,
            author,
            library_use: None,
        },
    })
}

#[derive(Clone)]
pub(crate) struct ProjectionReceipt {
    pub(crate) id: ObjectId,
    pub(crate) repository_id: String,
    pub(crate) problem_id: Option<String>,
    pub(crate) record: ProofRecord,
    // Presence and BSON type matter for historical settlement.
    scope: Option<Bson>,
    installation_id: String,
    target_id: String,
    target_digest: String,
    baseline_sha: String,
}

impl ProjectionReceipt {
    // verus-boundary 8f6744170e8248ac3b310e33132b5740c55d2028d26d3408f21c0aa4e839e8dc Extracts the MongoDB receipt's scope, target and repository binding alongside its verified proof record.
    pub(crate) fn read(row: &Document) -> Option<Self> {
        let AcceptedProofRow { id, record } = verified_row(row)?;
        let text = |key| row.get_str(key).ok().map(str::to_owned);
        Some(Self {
            id,
            record,
            repository_id: text("repositoryId")?,
            problem_id: text("problemId"),
            scope: row.get("problemId").cloned(),
            installation_id: text("installationId")?,
            target_id: text("targetId")?,
            target_digest: text("targetDigest")?,
            baseline_sha: text("baselineSha")?,
        })
    }

    // verus-boundary c3e7e8f22d1e54aaa708818ac4359c2e9528a6ed96d101ab3e45a11897a73f55 Exposes the projected MongoDB author when its public decimal ID and login are usable.
    pub(crate) fn author(&self) -> Option<&ProofAuthor> {
        self.record
            .author
            .as_ref()
            .filter(|author| decimal(&author.github_id) && !author.login.is_empty())
    }

    // verus-boundary 4075c4d8de319b41217e77fbd7204089692f8763ff03f35d03b7213ff5be25aa Exposes the projected receipt's optional pull request number for citation formatting.
    pub(crate) fn pull_request_number(&self) -> &str {
        self.record
            .pull_request_number
            .as_deref()
            .unwrap_or_default()
    }

    // verus-boundary baf69f4e6cd3c77ad47d14eaeceb9acb4dd4eeb80797906e3d43a30986579f5f Forwards the projected BSON object ID and proof record to the public inscription encoder.
    pub(crate) fn inscription(&self, repository: &url::Url) -> ProofInscription {
        AcceptedProofRow {
            id: self.id,
            record: self.record.clone(),
        }
        .into_inscription(repository)
    }

    // verus-boundary 9aa50fb9e72b48aaa7126d88558e22c8de02d85b25b03edcb34f449ada13a6af Builds the projection sort key from the MongoDB run ID, attempt and reverse lexical login.
    pub(crate) fn login_order(&self) -> (u128, i64, std::cmp::Reverse<&str>) {
        (
            self.record
                .run_id
                .as_deref()
                .and_then(|s| s.parse().ok())
                .unwrap_or_default(),
            self.record.run_attempt.unwrap_or_default(),
            std::cmp::Reverse(self.author().map_or("", |author| &author.login)),
        )
    }
}

// verus-boundary 761c40828555e25ed2302b526424179f6a05ef9afc88abdc944100bac39959f0 Constructs the catalog MongoDB projection with optional honors title and tag fields.
pub(crate) fn problem_projection(honors: bool) -> Document {
    let mut projection = doc! {
        "_id": 1, "problemId": 1, "repository.id": 1, "repository.installationId": 1,
        "repository.url": 1, "target.id": 1, "target.digest": 1, "target.baselineSha": 1,
        "proofDecision": 1, "acceptedSolution.proofId": 1, "acceptedSolution.mergeSha": 1,
    };
    if honors {
        projection.extend(doc! {
            "title": 1, "translations.en.title": 1, "translations.zh.title": 1,
            "tags.category": 1, "tags.key": 1,
        });
    }
    projection
}

// verus-boundary f981684a7af7b0771102f2fd138bf4e16d074e2b0c117c7848f12ab644ad03f6 Reads the requested localized title from the BSON translation object.
pub(crate) fn projected_title<'a>(row: &'a Document, locale: &str) -> Option<&'a str> {
    row.get_document("translations")
        .and_then(|translations| translations.get_document(locale))
        .and_then(|translated| translated.get_str("title"))
        .ok()
}

// verus-boundary 1326f978fd950541f7ae4734f978d2e1913ce4c48ea03cb5538ab6d54b8e6408 Decodes a stored honors category or normalizes BSON form tags for the verified honor_category rule.
pub(crate) fn projected_category(row: &Document) -> HonorClassification {
    if let (Ok(category), Ok(other_source_form)) = (
        row.get_str("honorCategory"),
        row.get_bool("otherSourceForm"),
    ) {
        if let Ok(category) = serde_json::from_value(json!(category)) {
            return HonorClassification {
                category,
                other_source_form,
            };
        }
    }
    let keys = row
        .get_array("tags")
        .into_iter()
        .flatten()
        .filter_map(|tag| {
            let tag = tag.as_document()?;
            (tag.get_str("category").ok()? == "form")
                .then(|| tag.get_str("key").ok())
                .flatten()
        });
    catalog_policy::honor_category(crate::tags::source_forms(keys))
}

pub(crate) struct CatalogRow {
    pub(crate) problem: Document,
    pub(crate) decision: Option<ProofVerdict>,
    pub(crate) accepted: Option<Arc<ProjectionReceipt>>,
}

impl CatalogRow {
    // verus-boundary b5a7da0dd8ae5d5daf09c724fc32129dc496ce89a27299bb0e89431ac67edbb3 Reads the problemId string from the catalog's projected BSON.
    pub(crate) fn problem_id(&self) -> &str {
        self.problem.get_str("problemId").unwrap_or_default()
    }

    // verus-boundary 7d683271d4dbbf8f81e86abc75f97fdef5dfac93a95c36c6672c929bb437b94a Reads the MongoDB repository URL and uses the shared GitHub repository URL parser.
    pub(crate) fn repository(&self) -> Option<url::Url> {
        let text = self
            .problem
            .get_document("repository")
            .ok()?
            .get_str("url")
            .ok()?;
        problems::repository_url(text)
    }

    // verus-boundary 70842930a3d51d13a6380aadfbdecbb6bf564abdb47c8f46f7e0f4f8d8619bb4 Serializes the problem projection, receipt and accepted author into the durable honors row.
    pub(crate) fn materialized_fields(&self) -> Option<Value> {
        let receipt = self.accepted.as_ref()?;
        let author = receipt.author()?;
        let Value::Object(mut fields) = serde_json::to_value(&receipt.record).ok()? else {
            return None;
        };
        let classification = projected_category(&self.problem);
        fields.remove("author");
        fields.extend([
            ("githubId".into(), json!(author.github_id)),
            ("login".into(), json!(author.login)),
            ("receiptId".into(), json!(receipt.id.to_hex())),
            (
                "verifiedAt".into(),
                json!(receipt.id.timestamp().timestamp_millis()),
            ),
            ("repositoryId".into(), json!(receipt.repository_id)),
            ("repositoryUrl".into(), json!(self.repository()?.as_str())),
            ("installationId".into(), json!(receipt.installation_id)),
            ("targetId".into(), json!(receipt.target_id)),
            ("targetDigest".into(), json!(receipt.target_digest)),
            ("baselineSha".into(), json!(receipt.baseline_sha)),
            ("scoped".into(), json!(receipt.scope.is_some())),
            ("decision".into(), json!(self.decision?)),
            ("honorCategory".into(), json!(classification.category)),
            (
                "otherSourceForm".into(),
                json!(classification.other_source_form),
            ),
            ("title".into(), json!(self.problem.get_str("title").ok())),
            (
                "titleEn".into(),
                json!(projected_title(&self.problem, "en")),
            ),
            (
                "titleZh".into(),
                json!(projected_title(&self.problem, "zh")),
            ),
        ]);
        Some(Value::Object(fields))
    }

    // verus-boundary e6c7451a25bb4f1d42c1ad8a5727d97f847367e4d4abfbfe43555ec745a8ed13 Deserializes a materialized MongoDB honors row and reconstructs its problem and receipt bindings.
    pub(crate) fn read_materialized(mut fields: Document) -> Option<Self> {
        let text = |key| fields.get_str(key).ok().map(str::to_owned);
        let problem_id = text("_id")?;
        let scope = fields.get_bool("scoped").ok()?.then(|| problem_id.clone());
        let receipt = ProjectionReceipt {
            id: ObjectId::parse_str(text("receiptId")?).ok()?,
            repository_id: text("repositoryId")?,
            problem_id: scope.clone(),
            scope: scope.map(Bson::String),
            installation_id: text("installationId")?,
            target_id: text("targetId")?,
            target_digest: text("targetDigest")?,
            baseline_sha: text("baselineSha")?,
            record: {
                let mut record: ProofRecord =
                    mongodb::bson::deserialize_from_document(fields.clone()).ok()?;
                record.author = Some(ProofAuthor {
                    github_id: text("githubId")?,
                    login: text("login")?,
                });
                record
            },
        };
        let decision = policy::parse_verdict(fields.get_str("decision").ok()?)?;
        let mut problem = doc! {
            "problemId": problem_id, "repository": {"url": text("repositoryUrl")?},
            "honorCategory": text("honorCategory")?,
            "otherSourceForm": fields.get_bool("otherSourceForm").ok()?,
        };
        if let Some(title) = fields.remove("title") {
            problem.insert("title", title);
        }
        problem.insert(
            "translations",
            doc! {
                "en": {"title": fields.remove("titleEn").unwrap_or(Bson::Null)},
                "zh": {"title": fields.remove("titleZh").unwrap_or(Bson::Null)},
            },
        );
        Some(Self {
            problem,
            decision: Some(decision),
            accepted: Some(Arc::new(receipt)),
        })
    }
}

// verus-boundary 53603ff179a218e2953569d573dd2c147f29fe8a3c76bd585b164ef5c744cb93 Reads the accepted proof ObjectId from a projected MongoDB problem.
fn accepted_id(problem: &Document) -> Option<ObjectId> {
    problem
        .get_document("acceptedSolution")
        .ok()?
        .get_object_id("proofId")
        .ok()
}

// verus-boundary 26b569a8bfa3d6798343ac6f3c7cccd4be7950fd1f066511383ee7429e7fef99 Decodes catalog repository, target and problem fields from BSON for the verified catalog_receipt predicate.
pub(crate) fn receipt_matches(problem: &Document, receipt: &ProjectionReceipt) -> bool {
    let (Ok(repository), Ok(target), Ok(problem_id)) = (
        problem.get_document("repository"),
        problem.get_document("target"),
        problem.get_str("problemId"),
    ) else {
        return false;
    };
    policy::catalog_receipt(
        repository.get_str("id").ok() == Some(receipt.repository_id.as_str()),
        repository.get_str("installationId").ok() == Some(receipt.installation_id.as_str()),
        target.get_str("id").ok() == Some(receipt.target_id.as_str()),
        target.get_str("digest").ok() == Some(receipt.target_digest.as_str()),
        target.get_str("baselineSha").ok() == Some(receipt.baseline_sha.as_str()),
        receipt
            .scope
            .as_ref()
            .map(|_| receipt.problem_id.as_deref() == Some(problem_id)),
    )
}

// verus-boundary b728e5ab69c48b1251a2e4562a20d2696471acc2e0569ae6623ddf37746737b0 Queries ready MongoDB problems with the requested acceptance filter before resolving their receipts.
pub(crate) async fn project_catalog(
    store: &store::Store,
    accepted_only: bool,
) -> Result<Vec<CatalogRow>> {
    let mut filter = problems::ready();
    if accepted_only {
        filter.insert("acceptedSolution.proofId", doc! {"$type": "objectId"});
    }
    project_problems(store, filter, accepted_only).await
}

// verus-boundary f878dd544c56c95a8d5cc29aa6b4f3d8492a04d71ab1a2309168deed10793857 Looks up one registered problem and resolves its associated MongoDB receipts.
pub(crate) async fn project_problem(store: &store::Store, id: &str) -> Result<Option<CatalogRow>> {
    let mut filter = problems::ready();
    filter.insert("problemId", id);
    Ok(project_problems(store, filter, true).await?.pop())
}

// verus-boundary 84a5d0a74914600779001d16aab936291502c726e6e4e75499516f42ea4898f7 Loads the catalog problem projection from MongoDB then calls the shared receipt resolver.
async fn project_problems(
    store: &store::Store,
    filter: Document,
    accepted_only: bool,
) -> Result<Vec<CatalogRow>> {
    let problems = flat_find(
        &store.problems_with_decisions(),
        filter,
        problem_projection(accepted_only),
    )
    .await?;
    resolve_catalog(store, problems, Vec::new()).await
}

// verus-boundary 42bce3a716c279fb867b648914d44fbabf413bb3b8833dcfdcd28806f4971317 Reads the author's receipts and relevant MongoDB problems and resolves their frozen catalog bindings.
pub(crate) async fn author_catalog(
    store: &store::Store,
    author: &str,
    stamp: Option<honors_projection::ProjectionStamp>,
) -> Result<(Vec<Arc<ProjectionReceipt>>, Vec<CatalogRow>)> {
    let records = flat_find(
        &store.durable_collection(store::PROOF_RECORDS),
        doc! {"author.githubId": author},
        receipt_projection(),
    )
    .await?;
    let receipts: Vec<_> = records
        .iter()
        .filter_map(|row| {
            (row.get_document("author").ok()?.get_str("githubId").ok()? == author)
                .then(|| ProjectionReceipt::read(row))
                .flatten()
                .map(Arc::new)
        })
        .collect();
    if let Some(rows) = store
        .honors_projection
        .read(store, Some(author), stamp)
        .await
    {
        return Ok((receipts, rows));
    }
    if receipts.is_empty() {
        return Ok((receipts, Vec::new()));
    }
    let mut filter = problems::ready();
    filter.insert(
        "acceptedSolution.proofId",
        doc! {"$in": receipts.iter().map(|receipt| receipt.id).collect::<Vec<_>>()},
    );
    let problems = flat_find(
        &store.problems_with_decisions(),
        filter,
        problem_projection(true),
    )
    .await?;
    let author_rows = resolve_catalog(store, problems, receipts.clone()).await?;
    Ok((receipts, author_rows))
}

/// Resolve the selected decision separately from the accepted solution. When
/// a decision field is absent the oldest verified unscoped receipt wins.
// verus-boundary ff8bfceed15d6ab0ae623a851c1793d5260bfb8e98cef5f179e47feb1f7563b9 Batch-loads missing receipts from MongoDB and assembles catalog rows using validated receipt identities.
async fn resolve_catalog(
    store: &store::Store,
    problems: Vec<Document>,
    known: Vec<Arc<ProjectionReceipt>>,
) -> Result<Vec<CatalogRow>> {
    use std::collections::{HashMap, HashSet};
    let records = store.durable_collection(store::PROOF_RECORDS);
    let mut receipts: HashMap<_, _> = known.into_iter().map(|row| (row.id, row)).collect();
    let mut ids = HashSet::new();
    for problem in &problems {
        ids.extend(
            [
                accepted_id(problem),
                problem.get_object_id("proofDecision").ok(),
            ]
            .into_iter()
            .flatten()
            .filter(|id| !receipts.contains_key(id)),
        );
    }
    if !ids.is_empty() {
        let rows = flat_find(
            &records,
            doc! {"_id": {"$in": ids.into_iter().collect::<Vec<_>>()}},
            receipt_projection(),
        )
        .await?;
        receipts.extend(
            rows.iter()
                .filter_map(ProjectionReceipt::read)
                .map(|row| (row.id, Arc::new(row))),
        );
    }
    let accepted_receipt = |problem: &Document| {
        receipts
            .get(&accepted_id(problem)?)
            .filter(|receipt| receipt_matches(problem, receipt))
    };
    let legacy_repos: HashSet<_> = problems
        .iter()
        .filter_map(|problem| {
            if problem.contains_key("proofDecision") {
                return None;
            }
            problem.get_document("repository").ok()?.get_str("id").ok()
        })
        .collect();
    let mut legacy: HashMap<String, Vec<ProjectionReceipt>> = HashMap::new();
    if !legacy_repos.is_empty() {
        let rows = flat_find(
            &records,
            doc! {"repositoryId": {"$in": legacy_repos.into_iter().collect::<Vec<_>>()},
            "problemId": {"$exists": false}},
            receipt_projection(),
        )
        .await?;
        for row in rows.iter().filter_map(ProjectionReceipt::read) {
            legacy
                .entry(row.repository_id.clone())
                .or_default()
                .push(row);
        }
        for receipts in legacy.values_mut() {
            receipts.sort_unstable_by_key(|receipt| receipt.id);
        }
    }
    Ok(problems
        .into_iter()
        .map(|problem| {
            let candidate = accepted_receipt(&problem);
            let decision = match problem.get("proofDecision") {
                Some(Bson::ObjectId(id)) => receipts
                    .get(id)
                    .map(Arc::as_ref)
                    .filter(|receipt| receipt_matches(&problem, receipt)),
                Some(_) => None,
                None => {
                    let legacy = problem
                        .get_document("repository")
                        .ok()
                        .and_then(|repository| repository.get_str("id").ok())
                        .and_then(|id| legacy.get(id))
                        .and_then(|rows| {
                            rows.iter()
                                .find(|receipt| receipt_matches(&problem, receipt))
                        });
                    legacy
                }
            }
            .map(|receipt| receipt.record.verdict);
            let mut row = CatalogRow {
                problem,
                decision,
                accepted: candidate.cloned(),
            };
            let valid = row.decision.is_some()
                && row.repository().is_some()
                && row
                    .accepted
                    .as_ref()
                    .is_some_and(|receipt| receipt.author().is_some())
                && row
                    .problem
                    .get_document("acceptedSolution")
                    .and_then(|ptr| ptr.get_str("mergeSha"))
                    .is_ok_and(|merge| merge.len() == 40 && sha(merge));
            if !valid {
                row.accepted = None;
            }
            row
        })
        .collect())
}
