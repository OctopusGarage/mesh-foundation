use mesh_replication::history::{
    HistoryBinding, HistoryCursor, HistoryLimits, HistoryPage, HistoryRecord, fetch_page,
};
use mesh_replication::pull::Record;

fn fixture(binding: HistoryBinding, before: u64) -> Option<HistoryPage> {
    let (positions, next, examined): (&[u8], Option<u64>, usize) = match before {
        10 => (&[9], Some(9), 1),
        9 => (&[], Some(5), 4),
        5 => (&[4, 2], None, 4),
        _ => return None,
    };
    Some(HistoryPage {
        binding,
        records: positions
            .iter()
            .map(|&position| HistoryRecord {
                position: u64::from(position),
                record: Record {
                    id: [position; 32],
                    body: vec![position],
                },
            })
            .collect(),
        next: next.map(|before| HistoryCursor { binding, before }),
        examined,
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mode = std::env::args().nth(1).expect("expected fixture mode");
    let binding = HistoryBinding {
        scope: [1; 32],
        source: [2; 32],
        authority: [3; 32],
        snapshot: [4; 32],
        upper: 10,
    };
    let mut cursor = (mode == "resume").then_some(HistoryCursor { binding, before: 9 });
    let mut ids = Vec::new();
    let mut requests = Vec::new();
    let mut exhausted = false;
    for _ in 0..3 {
        let progress = fetch_page(
            binding,
            cursor,
            HistoryLimits::default(),
            || true,
            async |request| {
                requests.push(request.before);
                fixture(binding, request.before).ok_or("unexpected request")
            },
            |page| {
                ids.extend(page.records.iter().map(|r| r.record.id[0]));
                Ok::<_, ()>(())
            },
        )
        .await
        .expect("SDK rejected page");
        cursor = progress.next;
        exhausted = progress.exhausted;
        if exhausted || (mode == "stop-on-empty" && progress.committed == 0) {
            break;
        }
    }
    println!(r#"{{"ids":{ids:?},"requests":{requests:?},"exhausted":{exhausted}}}"#);
}
