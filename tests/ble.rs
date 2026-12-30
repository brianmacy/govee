#[tokio::test]
async fn with_retries_stops_at_first_success() {
    use std::cell::Cell;
    use std::time::Duration;
    let calls = Cell::new(0);
    let r = govee_ctl::ble::with_retries(10, Duration::ZERO, || {
        calls.set(calls.get() + 1);
        let n = calls.get();
        async move {
            if n < 3 {
                anyhow::bail!("not yet")
            } else {
                Ok(n)
            }
        }
    })
    .await;
    assert_eq!(r.unwrap(), 3);
    assert_eq!(calls.get(), 3);
}

#[tokio::test]
async fn with_retries_gives_up_after_retries_plus_one_tries() {
    use std::cell::Cell;
    use std::time::Duration;
    let calls = Cell::new(0);
    let r: anyhow::Result<()> = govee_ctl::ble::with_retries(10, Duration::ZERO, || {
        calls.set(calls.get() + 1);
        async { anyhow::bail!("connecting: no answer in 15s") }
    })
    .await;
    assert_eq!(calls.get(), 11);
    let msg = format!("{:#}", r.unwrap_err());
    assert!(
        msg.contains("after 11 tries") && msg.contains("connecting"),
        "{msg}"
    );

    // retries 0: one try, the error unchanged.
    calls.set(0);
    let r: anyhow::Result<()> = govee_ctl::ble::with_retries(0, Duration::ZERO, || {
        calls.set(calls.get() + 1);
        async { anyhow::bail!("boom") }
    })
    .await;
    assert_eq!(calls.get(), 1);
    assert_eq!(format!("{:#}", r.unwrap_err()), "boom");
}
