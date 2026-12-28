//! The messaging section of the account export.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountExport, AccountStanding, BlockCheck, ExportError, ExportFuture, ExportSink, hex,
};
use ws_protocol::AccountId;

/// Writes each group that has a device of the account, or had one and keeps
/// it out or lets it back, in the order of the ids: the account's devices in
/// it, whether the account started it, the request to work together whose thread
/// it carries, or null, and the other accounts, without those
/// the hub deleted. It names none in a group that no device of the account
/// follows any more, because the person cannot see who joined since. The
/// README says what the export leaves out. Then each group that was started
/// again without the account, and the day. The new group is not among them, also
/// if the account left the old one.
pub(crate) struct MessagingExport;

/// Groups read at once.
const PAGE: i64 = 100;

type Row = (Vec<u8>, Vec<Vec<u8>>, Vec<Vec<u8>>, bool, Option<Vec<u8>>);

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = Vec::new();
    loop {
        let page: Vec<Row> = sqlx::query_as(
            "SELECT group_id, \
                 coalesce(array_agg(device_key_id ORDER BY device_key_id) FILTER ( \
                     WHERE account = $1 AND device_key_id IS NOT NULL), '{}'), \
                 coalesce(array_agg(DISTINCT account ORDER BY account) FILTER ( \
                     WHERE account <> $1 AND group_id IN ( \
                         SELECT group_id FROM messaging.members \
                         WHERE account = $1 AND NOT fell_behind AND NOT revoked \
                             AND NOT followed)), '{}'), \
                 EXISTS (SELECT 1 FROM messaging.groups g \
                     WHERE g.group_id = devices.group_id AND g.founder = $1), \
                 (SELECT thread FROM messaging.groups g WHERE g.group_id = devices.group_id) \
             FROM (SELECT group_id, device_key_id, account FROM messaging.members \
                 UNION ALL SELECT group_id, NULL, account FROM messaging.former \
                     WHERE account = $1) devices \
             WHERE group_id IN ( \
                 SELECT group_id FROM messaging.members WHERE account = $1 AND group_id > $2 \
                 UNION SELECT group_id FROM messaging.former JOIN messaging.groups USING (group_id) \
                     WHERE account = $1 AND group_id > $2 AND left_out IS DISTINCT FROM $1 \
                 ORDER BY group_id LIMIT $3) \
             GROUP BY group_id ORDER BY group_id",
        )
        .bind(&account.as_bytes()[..])
        .bind(&after)
        .bind(PAGE)
        .fetch_all(&mut *conn)
        .await?;
        let Some((last, ..)) = page.last() else {
            return write_left_out(conn, account, sink).await;
        };
        after.clone_from(last);
        for (group, devices, others, founder, thread) in page {
            let others = others.iter().map(|id| <[u8; 16]>::try_from(&id[..]));
            let mut others: Vec<_> = others
                .map(|id| id.map(AccountId::from_bytes))
                .collect::<Result<_, _>>()
                .map_err(|_| ExportError::Internal("a stored account id has another length"))?;
            let deleted = standing.deleted(conn, &others).await?;
            others.retain(|other| !deleted.contains(other));
            let devices: Vec<_> = devices.iter().map(|device| hex(device)).collect();
            let others: Vec<_> = others.iter().map(|other| hex(other.as_bytes())).collect();
            let data = json!({
                "group_id": hex(&group),
                "device_key_ids": devices,
                "founder": founder,
                "thread": thread.as_deref().map(hex),
                "other_accounts": others,
            });
            sink.record("group", &data).await?;
        }
    }
}

/// Writes the groups that the account knew and that others started again
/// without it. Neither who did so nor the new group is named.
async fn write_left_out(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let found: Vec<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT replaces[1], to_char(DATE '1970-01-01' + left_out_day::int, 'YYYY-MM-DD') \
         FROM messaging.groups WHERE left_out = $1 ORDER BY 1, 2",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(conn)
    .await?;
    for (group, day) in found {
        let data = json!({"group_id": hex(&group), "day": day});
        sink.record("left_out", &data).await?;
    }
    Ok(())
}

impl AccountExport for MessagingExport {
    fn section(&self) -> &'static str {
        "messaging"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, standing, account, sink))
    }
}
