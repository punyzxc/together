//! Will this network let a friend connect directly? Prints yes and no, never an address.
//! `cargo test -p together-link --test router -- --ignored --nocapture`

use iroh::{endpoint::presets, Endpoint, Watcher};
use std::time::Duration;

#[tokio::test]
#[ignore = "uses the internet"]
async fn what_the_router_allows() {
    let ep = Endpoint::bind(presets::N0).await.expect("a network");
    let mut report = ep.net_report();
    let r = tokio::time::timeout(Duration::from_secs(15), report.initialized());
    let r = r.await.expect("a report");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let r = report.get().unwrap_or(r);
    eprintln!(
        "UDP over IPv4 {}, IPv6 {}; another door for every friend: {:?}",
        r.udp_v4,
        r.udp_v6,
        r.mapping_varies_by_dest()
    );
    ep.close().await;
}
