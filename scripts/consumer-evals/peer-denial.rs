#[tokio::test]
async fn denied_append_preserves_existing_state_and_retry_is_idempotent() -> Result<()> {
    use mesh_replication::range::RangeRead;

    let directory = tempfile::tempdir()?;
    let path = directory.path().join("peer.sqlite");
    let mut store = Store::open(&path)?;
    let records = [record(b"existing"), record(b"retry later")];
    assert_eq!(exchange(&mut store, &records[..1], true, false).await?, 1);

    assert!(store.checkpoint.is_some());
    // The pinned SDK release exposes Debug, but no equality or encoding API.
    let checkpoint = format!("{:?}", store.checkpoint);
    let revision = store.snapshot()?.revision();
    let bypass_denial = std::env::var_os("MESH_EVAL_BYPASS_DENIAL").is_some();
    let error = exchange(&mut store, &records, bypass_denial, false)
        .await
        .expect_err("denied append must fail");
    assert!(
        error.to_string().contains("authorization revoked"),
        "{error}"
    );
    assert_eq!(store.count()?, 1);
    assert_eq!(store.snapshot()?.revision(), revision);
    assert_eq!(format!("{:?}", store.checkpoint), checkpoint);

    assert_eq!(exchange(&mut store, &records, true, false).await?, 1);
    assert_eq!(exchange(&mut store, &records, true, false).await?, 0);
    drop(store);
    let reopened = Store::open(&path)?;
    assert_eq!(reopened.count()?, 2);
    assert_eq!(reopened.snapshot()?.revision(), revision + 1);
    Ok(())
}
