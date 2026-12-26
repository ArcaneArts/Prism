use std::future::{poll_fn, Future};
use std::task::Poll;
use std::time::Duration;

use prism_db::PrismDb;
use sqlx::{Connection, Executor, PgConnection};

/// A request that is dropped while its transaction starts must not leave that transaction open on
/// the connection. The next one would write into it, and nobody would ever commit that.
#[tokio::test]
async fn a_request_cancelled_as_its_transaction_starts_leaves_nothing_open() {
    let root = tempfile::tempdir().unwrap();
    let db = PrismDb::connect(root.path(), None).await.unwrap();
    let pool = db.pool();
    pool.execute("CREATE TABLE saved (number INT)")
        .await
        .unwrap();
    let options = pool.connect_options();
    let mut other = PgConnection::connect_with(&options).await.unwrap();
    for polls in 1..=8 {
        let mut begin = Box::pin(pool.begin());
        for _ in 0..polls {
            let done = poll_fn(|cx| Poll::Ready(begin.as_mut().poll(cx).is_ready())).await;
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(begin);
        // The connection returns to the pool on a task of its own.
        tokio::time::sleep(Duration::from_millis(50)).await;
        // Any idle connection can get the next write, so go through all of them.
        let writes = pool.num_idle().max(1) as i64 + 1;
        for _ in 0..writes {
            sqlx::query("INSERT INTO saved VALUES ($1)")
                .bind(polls)
                .execute(pool)
                .await
                .unwrap();
        }
        let saved: i64 = sqlx::query_scalar("SELECT count(*) FROM saved WHERE number = $1")
            .bind(polls)
            .fetch_one(&mut other)
            .await
            .unwrap();
        assert_eq!(saved, writes, "cancelled after {polls} polls, a later write was lost");
    }
    other.close().await.unwrap();
    db.shutdown().await;
}
