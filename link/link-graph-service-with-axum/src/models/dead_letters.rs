//! `dead_letters` model: bus records that can never be applied (spec
//! §10.3). There is no read API; an operator inspects the table.

use axa::postgres_sqlx::Db;
use chrono::{DateTime, FixedOffset};

use super::ModelResult;

/// One kept record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    /// Row id, in arrival order.
    pub id: i64,
    /// The topic it was read from.
    pub topic: String,
    /// The partition it was read from.
    pub partition_id: i32,
    /// Its offset in that partition.
    pub offset_val: i64,
    /// Failure class, as in the malformed-events metric.
    pub reason: String,
    /// The error text.
    pub error: String,
    /// The record's bytes, unchanged.
    pub payload: Vec<u8>,
    /// When it was kept.
    pub created_at: DateTime<FixedOffset>,
}

impl Model {
    /// Keep a record. A redelivery of one already kept is a no-op.
    ///
    /// # Errors
    ///
    /// When the insert fails.
    pub async fn keep(
        db: impl Into<Db<'_>>,
        topic: &str,
        partition_id: i32,
        offset_val: i64,
        reason: &str,
        error: &str,
        payload: &[u8],
    ) -> ModelResult<()> {
        let mut conn = db.into().acquire().await?;
        sqlx::query!(
            "INSERT INTO dead_letters
                 (topic, partition_id, offset_val, reason, error, payload)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT DO NOTHING",
            topic,
            partition_id,
            offset_val,
            reason,
            error,
            payload,
        )
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    /// Every kept record, oldest first.
    ///
    /// # Errors
    ///
    /// When the query fails.
    pub async fn all(db: impl Into<Db<'_>>) -> ModelResult<Vec<Self>> {
        let mut conn = db.into().acquire().await?;
        let rows = sqlx::query_as!(
            Self,
            "SELECT id, topic, partition_id, offset_val, reason, error, payload, created_at
             FROM dead_letters ORDER BY id",
        )
        .fetch_all(&mut *conn)
        .await?;
        Ok(rows)
    }
}
