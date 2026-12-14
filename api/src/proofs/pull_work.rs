//! The signed webhook records work in MongoDB before acknowledging it. Only
//! the worker reads GitHub and decides whether a currently open PR may stay.
use super::*;

// One provider list page. For larger bursts a sweep bounds the Mongo document.
const PULLS_PER_PAGE: i32 = 100;
const ALL: &str = "*";

// verus-boundary 4e2605310cecb2fa31b9b382a4caa5eb1fea983a555aadfd55655ce8e904f30c Builds the durable identity for one registered topic from its exact MongoDB proof binding.
fn identity(registration: &Registration) -> Document {
    let mut binding = registration.proof_filter();
    binding.insert("problemId", &registration.problem_id);
    binding
}

// verus-boundary 598c411d884c3c529609a855060c2701fc89b12527782145e8d40810e465bfe1 Constructs a MongoDB aggregation expression merging PR numbers, with a bounded set and full-sweep subsumption.
fn combine(left: &str, right: Bson) -> Document {
    let union = doc! {"$setUnion":[{"$ifNull":[left, []]}, right]};
    doc! {"$let":{
        "vars":{"pulls":union},
        "in":{"$cond":[
            {"$or":[{"$in":[ALL, "$$pulls"]}, {"$gt":[{"$size":"$$pulls"}, PULLS_PER_PAGE]}]},
            [ALL], "$$pulls"
        ]}
    }}
}

// verus-boundary 2fa52497d97db00239bdabee4ab08e696144851c89d75b6887258cdea9884832 Atomically coalesces a signed event with pending MongoDB work and wakes the worker after durable acknowledgement.
pub(super) async fn enqueue(
    app: &App,
    registration: &Registration,
    number: Option<u64>,
) -> Result<()> {
    let number = number
        .map(|n| n.to_string())
        .unwrap_or_else(|| ALL.to_owned());
    let queue = app.store.pull_work().await?;
    let key = doc! {"_id":identity(registration)};
    let update = vec![doc! {"$set":{
        "pending":combine("$pending", Bson::Array(vec![number.into()])),
        // Intake cannot shorten another worker's lease or a provider-imposed delay.
        "dueAt":{"$ifNull":["$dueAt", "$$NOW"]}
    }}];
    match queue
        .update_one(key.clone(), update.clone())
        .upsert(true)
        .await
    {
        Err(error) if store::duplicate_key(&error) => {
            // A concurrent first intake inserted the row. It may also have finished already.
            queue.update_one(key, update).upsert(true).await?;
        }
        result => {
            result?;
        }
    }
    app.pull_wakeup.notify_one();
    Ok(())
}

// verus-boundary 282220655343c0dd6f9a1fef9603bd3d948c96e192e8bbea399d0e563916b780 Joins due PR work on process startup and waits for the existing runtime's notifications or recovery tick.
pub(super) async fn run(app: &App) {
    loop {
        match process_one(app).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => tracing::warn!(event = "proof_pull_work_unavailable", code = error.1),
        }
        tokio::select! {
            _ = app.pull_wakeup.notified() => {},
            _ = tokio::time::sleep(Duration::from_secs(60)) => {},
        }
    }
}

// verus-boundary 9803834054ff66f7327e466c6d45bbb305d61f6ce48a64760054f46602e3d012 Supplies MongoDB with the next lease expiration for a running PR admission check.
fn lease_end() -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + RECEIPT_LEASE_MS)
}

// verus-boundary 5e23d317dd887f6fd57202e0a69a734f957d9b9e62b25797e1e6c402756aff21 Claims an indexed due topic, renews its lease during GitHub I/O and records the repository and claimed scopes on deferral.
pub(super) async fn process_one(app: &App) -> Result<bool> {
    let queue = app.store.pull_work().await?;
    let token = ObjectId::new();
    let claim = vec![doc! {"$set":{
        "active":combine("$active", "$pending".into()),
        "pending":[], "claim":token, "dueAt":lease_end()
    }}];
    let Some(job) = queue
        .find_one_and_update(doc! {"dueAt":{"$lte":DateTime::now()}}, claim)
        .sort(doc! {"dueAt":1})
        .return_document(ReturnDocument::After)
        .await?
    else {
        return Ok(false);
    };
    let key = doc! {"_id":job.get("_id"), "claim":token};
    let work = provisioning::with_rate_limit(Box::pin(reconcile(app, &job)));
    tokio::pin!(work);
    let (result, reset) = loop {
        tokio::select! {
            outcome = &mut work => break outcome,
            _ = tokio::time::sleep(Duration::from_millis(RECEIPT_LEASE_MS as u64 / 2)) => {
                if queue.update_one(key.clone(), doc!{"$set":{"dueAt":lease_end()}}).await?.matched_count == 0 {
                    return Ok(true);
                }
            }
        }
    };
    if let Err(error) = result {
        let retry = reset
            .map(|value| value.saturating_mul(1000))
            .unwrap_or_else(|| DateTime::now().timestamp_millis() + AUTHOR_RETRY_MS);
        queue
            .update_one(key, doc! {"$set":{"dueAt":DateTime::from_millis(retry)}})
            .await?;
        tracing::warn!(
            event = "proof_pull_work_deferred",
            code = error.1,
            repository_id = job.get_document("_id").and_then(|id| id.get_str("repositoryId")).ok(),
            pulls = ?job.get_array("active").ok(),
            retry_at_ms = retry
        );
        return Ok(true);
    }
    // Events arriving after a claim are newer observations, even for the same PR
    // (for example, a reopen while the close request was in flight).
    let mut finished = key.clone();
    finished.insert("pending", Bson::Array(Vec::new()));
    if queue.delete_one(finished).await?.deleted_count == 0 {
        queue
            .update_one(
                key,
                doc! {"$unset":{"active":"","claim":""}, "$currentDate":{"dueAt":true}},
            )
            .await?;
    }
    Ok(true)
}

// verus-boundary 79478104569b656da32f5e1f70d75fbe684fe2186a3b24b41da00015fa661e32 Rechecks the registered topic and reconciles the claimed set of PRs using one protected main and first-solution observation.
async fn reconcile(app: &App, job: &Document) -> Result<()> {
    let saved = job.get_document("_id").map_err(|_| BAD_REGISTRY)?;
    let repository = stored_id(saved, "repositoryId")?
        .parse()
        .map_err(|_| BAD_REGISTRY)?;
    let Some(problem) = ready_repository(app, repository).await? else {
        return Ok(());
    };
    let registration = Registration::read(&problem)?;
    if identity(&registration) != *saved {
        return Ok(());
    }
    let scopes = job.get_array("active").map_err(|_| BAD_REGISTRY)?;
    if scopes.iter().any(|value| value.as_str() == Some(ALL)) {
        return update_pull_access(app, &problem, &registration, None).await;
    }
    let numbers = scopes
        .iter()
        .map(|value| {
            value
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(BAD_REGISTRY)
        })
        .collect::<Result<Vec<_>>>()?;
    update_pull_access(app, &problem, &registration, Some(&numbers)).await
}
