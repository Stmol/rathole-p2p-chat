use super::*;
use futures_util::FutureExt;

fn profile(keys: &Keys, revision: u64, name: &str) -> Event {
    EventBuilder::new(Kind::Metadata, json!({"name": name}).to_string())
        .custom_created_at(Timestamp::from_secs(revision))
        .finalize(keys)
        .unwrap()
}

#[tokio::test]
async fn sends_only_the_approved_filter_and_discloses_no_relay_text() {
    let spare = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let spare_relay = Relay::parse(&format!("ws://{}", spare.local_addr().unwrap())).unwrap();
    let query = NameQuery::parse("Алиса").unwrap();
    let mut forged = profile(&Keys::generate(), 1, "Алиса");
    forged.content.push(' ');
    let unrelated = EventBuilder::new(Kind::TextNote, "Алиса")
        .finalize(&Keys::generate())
        .unwrap();
    let rejection = "unsupported: filter contains unknown elements\u{1b}private";
    let mut selected = Vec::new();
    let mut tasks = Vec::new();
    for response in [
        eose(),
        json!(["CLOSED", SUBSCRIPTION, rejection]).to_string(),
        json!(["NOTICE", "Unknown filter: search"]).to_string(),
        json!(["CLOSED", "wrong", rejection]).to_string(),
        json!(["EOSE", "wrong"]).to_string(),
        reply(&forged),
        reply(&unrelated),
        json!(["NOTICE", "unsupported: unrelated private"]).to_string(),
    ] {
        let (relay, task) = server(vec![response]).await;
        selected.push(relay);
        tasks.push(task);
    }
    let mut offered = selected.clone();
    offered.push(spare_relay);
    let results = search_names(&SearchRelays::selected(&offered, selected).unwrap(), &query).await;
    for task in tasks {
        assert_eq!(
            task.await.unwrap(),
            json!(["REQ", SUBSCRIPTION, {"kinds":[0], "search":"Алиса", "limit":20}])
        );
    }
    assert!(spare.accept().now_or_never().is_none());
    assert!(results.profiles.is_empty());
    assert!(!format!("{:?}", results.sources).contains("private"));
    let statuses: Vec<_> = results.sources.into_iter().map(|s| s.status).collect();
    assert!(matches!(
        statuses.as_slice(),
        [
            SourceStatus::Empty,
            SourceStatus::Unsupported,
            SourceStatus::Unsupported,
            SourceStatus::Invalid(_),
            SourceStatus::Invalid(_),
            SourceStatus::InvalidSignature,
            SourceStatus::Invalid(_),
            SourceStatus::Invalid(_)
        ]
    ));
}

#[tokio::test]
async fn ambiguous_errors_do_not_establish_missing_search_support() {
    let query = NameQuery::parse("Bob").unwrap();
    for (response, unsupported) in [
        (
            json!([
                "CLOSED",
                SUBSCRIPTION,
                "error: unknown search backend error"
            ]),
            false,
        ),
        (
            json!(["CLOSED", SUBSCRIPTION, "rate-limited: search not supported"]),
            false,
        ),
        (json!(["NOTICE", "Unknown filter: search private"]), false),
        (json!(["NOTICE", "Search not supported"]), true),
    ] {
        let (relay, task) = server(vec![response.to_string()]).await;
        let results = search_names(&SearchRelays::explicit(relay), &query).await;
        task.await.unwrap();
        assert_eq!(
            results.sources[0].status == SourceStatus::Unsupported,
            unsupported
        );
        assert!(unsupported || matches!(results.sources[0].status, SourceStatus::Invalid(_)));
    }
}

#[tokio::test]
async fn merges_before_matching_and_requires_completion_of_the_unique_winner() {
    let first = Keys::generate();
    let namesake = Keys::generate();
    let interrupted = Keys::generate();
    let conflict = Keys::generate();
    let future = Keys::generate();
    let winner = profile(&first, 2, "Bob");
    let other = profile(&namesake, 1, "Bob");
    let complete = vec![
        reply(&profile(&first, 1, "Earlier")),
        reply(&winner),
        reply(&other),
        reply(&profile(&interrupted, 1, "Bob")),
        reply(&profile(&conflict, 1, "Bob")),
        reply(&profile(&future, 1, "Bob")),
        reply(&profile(&future, Timestamp::now().as_secs() + 3600, "Bob")),
        eose(),
    ];
    let partial = vec![
        reply(&winner),
        reply(&winner),
        reply(&profile(&interrupted, 2, "Bob")),
        reply(&profile(&conflict, 1, "Other")),
    ];
    let mut expected = [winner, other];
    expected.sort_by_key(|event| event.pubkey);
    for reverse in [false, true] {
        let (a, task_a) = server(complete.clone()).await;
        let (b, task_b) = server(partial.clone()).await;
        let selected = if reverse { vec![b, a] } else { vec![a, b] };
        let relays = SearchRelays::selected(&selected, selected.clone()).unwrap();
        let results = search_names(&relays, &NameQuery::parse("Bob").unwrap()).await;
        task_a.await.unwrap();
        task_b.await.unwrap();
        assert!(
            results
                .sources
                .iter()
                .any(|source| matches!(source.status, SourceStatus::Incomplete(_)))
        );
        assert_eq!(results.rejected, 3);
        assert_eq!(results.profiles.len(), 2);
        for ((account, proof), event) in results.profiles.iter().zip(&expected) {
            assert_eq!(account.hex(), event.pubkey.to_hex());
            assert_eq!(proof.event().id, event.id);
        }
    }
}

#[tokio::test]
async fn pending_index_reads_share_a_deadline_and_drop_sockets_on_cancellation() {
    for cancel in [false, true] {
        let a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let b = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let selected = [&a, &b].map(|listener| {
            Relay::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap()
        });
        let relays = SearchRelays::selected(&selected, selected.to_vec()).unwrap();
        let client =
            tokio::spawn(
                async move { search_names(&relays, &NameQuery::parse("Bob").unwrap()).await },
            );
        let mut sockets = Vec::new();
        for listener in [a, b] {
            let mut socket = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            socket.next().await.unwrap().unwrap();
            sockets.push(socket);
        }
        if cancel {
            client.abort();
            assert!(matches!(client.await, Err(error) if error.is_cancelled()));
        } else {
            tokio::time::pause();
            tokio::time::advance(DEADLINE).await;
            let results = client.await.unwrap();
            tokio::time::resume();
            assert_eq!(results.sources.len(), 2);
            assert!(results.sources.iter().all(|source| matches!(
                &source.status, SourceStatus::Unavailable(error) if error.contains("deadline")
            )));
        }
        for mut socket in sockets {
            assert!(!matches!(socket.next().await, Some(Ok(_))));
        }
    }
}
