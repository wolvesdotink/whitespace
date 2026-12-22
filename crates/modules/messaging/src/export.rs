//! The messaging section of the account export.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountExport, AccountStanding, BlockCheck, ExportError, ExportFuture, ExportSink, hex,
};
use ws_protocol::AccountId;

/// Writes each group that has a device of the account, in the order of the
/// ids: the account's devices in it and the other accounts, without those
/// the hub deleted. It names none in a group that no device of the account
/// follows any more, because the person cannot see who joined since. The
/// README says what the export leaves out.
pub(crate) struct MessagingExport;

/// Groups read at once.
const PAGE: i64 = 100;

type Row = (Vec<u8>, Vec<Vec<u8>>, Vec<Vec<u8>>);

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
                 array_agg(device_key_id ORDER BY device_key_id) FILTER (WHERE account = $1), \
                 coalesce(array_agg(DISTINCT account ORDER BY account) FILTER ( \
                     WHERE account <> $1 AND group_id IN ( \
                         SELECT group_id FROM messaging.members \
                         WHERE account = $1 AND NOT fell_behind AND NOT revoked)), '{}') \
             FROM messaging.members WHERE group_id IN ( \
                 SELECT DISTINCT group_id FROM messaging.members \
                 WHERE account = $1 AND group_id > $2 ORDER BY group_id LIMIT $3) \
             GROUP BY group_id ORDER BY group_id",
        )
        .bind(&account.as_bytes()[..])
        .bind(&after)
        .bind(PAGE)
        .fetch_all(&mut *conn)
        .await?;
        let Some((last, ..)) = page.last() else {
            return Ok(());
        };
        after.clone_from(last);
        for (group, devices, others) in page {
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
                "other_accounts": others,
            });
            sink.record("group", &data).await?;
        }
    }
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
