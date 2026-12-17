//! Followed channels (in the order they were added) and the last successful sync per channel.

use std::collections::BTreeMap;

use paparats_core::{ChannelId, ChannelInfo, ChannelSubscription, IsoDate};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::{Result, Storage, StorageError, from_json, to_json};

/// A user-added third-party community channel persisted locally.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredCustomChannel {
    pub channel_id: ChannelId,
    pub manifest_url: String,
    pub info: ChannelInfo,
}

fn subscriptions(conn: &Connection) -> Result<Vec<ChannelSubscription>> {
    let mut stmt = conn.prepare(
        "SELECT channel_id, paused, stale_acknowledged FROM channel_subscriptions
         ORDER BY position, channel_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ChannelSubscription {
            channel_id: r.get(0)?,
            paused: r.get(1)?,
            stale_acknowledged: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn insert_subscription(tx: &Transaction<'_>, sub: &ChannelSubscription) -> Result<bool> {
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO channel_subscriptions (channel_id, position, paused, stale_acknowledged)
         VALUES (?1, (SELECT COALESCE(MAX(position), -1) + 1 FROM channel_subscriptions), ?2, ?3)",
        params![sub.channel_id, sub.paused, sub.stale_acknowledged],
    )?;
    Ok(inserted > 0)
}

fn update_flag(tx: &Transaction<'_>, sql: &str, channel_id: &str, value: bool) -> Result<()> {
    if tx.execute(sql, params![channel_id, value])? == 0 {
        return Err(StorageError::NotFound(format!(
            "subscription to {channel_id}"
        )));
    }
    Ok(())
}

impl Storage {
    /// Followed channels, in the order they were added.
    pub fn subscriptions(&self) -> Result<Vec<ChannelSubscription>> {
        self.read(subscriptions)
    }

    /// Follows a channel (switched on, callout not acknowledged). Following twice is a no-op.
    /// Returns the subscriptions.
    pub fn subscribe(&self, channel_id: &str) -> Result<Vec<ChannelSubscription>> {
        self.with_tx(|tx| {
            insert_subscription(
                tx,
                &ChannelSubscription {
                    channel_id: channel_id.to_owned(),
                    paused: false,
                    stale_acknowledged: false,
                },
            )?;
            subscriptions(tx)
        })
    }

    /// Unfollows a channel (forgetting its paused/acknowledged flags). Returns the subscriptions.
    pub fn unsubscribe(&self, channel_id: &str) -> Result<Vec<ChannelSubscription>> {
        self.with_tx(|tx| {
            tx.execute(
                "DELETE FROM channel_subscriptions WHERE channel_id = ?1",
                [channel_id],
            )?;
            subscriptions(tx)
        })
    }

    /// Switches a followed channel off/on (`NotFound` when it is not followed).
    pub fn set_subscription_paused(
        &self,
        channel_id: &str,
        paused: bool,
    ) -> Result<Vec<ChannelSubscription>> {
        self.with_tx(|tx| {
            update_flag(
                tx,
                "UPDATE channel_subscriptions SET paused = ?2 WHERE channel_id = ?1",
                channel_id,
                paused,
            )?;
            subscriptions(tx)
        })
    }

    /// "Keep" on the stale callout (`NotFound` when the channel is not followed).
    pub fn acknowledge_stale(&self, channel_id: &str) -> Result<Vec<ChannelSubscription>> {
        self.with_tx(|tx| {
            update_flag(
                tx,
                "UPDATE channel_subscriptions SET stale_acknowledged = ?2 WHERE channel_id = ?1",
                channel_id,
                true,
            )?;
            subscriptions(tx)
        })
    }

    /// Last successful "Sync now" per channel (overrides the published `synced` date).
    pub fn channel_sync_dates(&self) -> Result<BTreeMap<ChannelId, IsoDate>> {
        self.read(|c| {
            let mut stmt = c.prepare("SELECT channel_id, synced FROM channel_sync")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn set_channel_synced(&self, channel_id: &str, date: &IsoDate) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO channel_sync (channel_id, synced) VALUES (?1, ?2)
                 ON CONFLICT(channel_id) DO UPDATE SET synced = excluded.synced",
                params![channel_id, date],
            )?;
            Ok(())
        })
    }

    /// Saves or updates a user-added third-party channel discovered by URL.
    pub fn save_custom_channel(&self, channel: &StoredCustomChannel) -> Result<()> {
        let info_json = to_json(&channel.info)?;
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO custom_channels (channel_id, manifest_url, info_json)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(channel_id) DO UPDATE SET
                     manifest_url = excluded.manifest_url,
                     info_json = excluded.info_json",
                params![channel.channel_id, channel.manifest_url, info_json],
            )?;
            Ok(())
        })
    }

    /// Every user-added third-party channel stored locally.
    pub fn custom_channels(&self) -> Result<Vec<StoredCustomChannel>> {
        self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT channel_id, manifest_url, info_json FROM custom_channels ORDER BY channel_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (channel_id, manifest_url, info_json) = row?;
                out.push(StoredCustomChannel {
                    channel_id,
                    manifest_url,
                    info: from_json(&info_json)?,
                });
            }
            Ok(out)
        })
    }

    /// Removes a user-added custom channel record.
    pub fn remove_custom_channel(&self, channel_id: &str) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute(
                "DELETE FROM custom_channels WHERE channel_id = ?1",
                [channel_id],
            )?;
            Ok(())
        })
    }

    /// Records the user's explicit approval to install an unsigned binary for this exact
    /// `(app_id, channel_id, version, sha256)` tuple from a community channel.
    pub fn approve_unsigned(
        &self,
        app_id: &str,
        channel_id: &str,
        version: &str,
        sha256: &str,
    ) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO unsigned_approvals (app_id, channel_id, version, sha256)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(app_id) DO UPDATE SET
                     channel_id = excluded.channel_id,
                     version = excluded.version,
                     sha256 = excluded.sha256",
                params![app_id, channel_id, version, sha256.to_ascii_lowercase()],
            )?;
            Ok(())
        })
    }

    /// Returns `true` only when the user explicitly approved this exact unsigned binary hash and
    /// version from `channel_id`.
    pub fn is_unsigned_approved(
        &self,
        app_id: &str,
        channel_id: &str,
        version: &str,
        sha256: &str,
    ) -> Result<bool> {
        let lower = sha256.to_ascii_lowercase();
        self.read(|c| {
            let found: Option<(String, String, String)> = c
                .query_row(
                    "SELECT channel_id, version, sha256 FROM unsigned_approvals WHERE app_id = ?1",
                    [app_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            Ok(found
                .is_some_and(|(ch, ver, hash)| ch == channel_id && ver == version && hash == lower))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> Storage {
        let s = Storage::open_in_memory().unwrap();
        s.seed_from_fixtures().unwrap();
        s
    }

    fn ids(subs: &[ChannelSubscription]) -> Vec<&str> {
        subs.iter().map(|s| s.channel_id.as_str()).collect()
    }

    #[test]
    fn follow_and_unfollow_in_order() {
        let s = seeded();
        assert_eq!(
            ids(&s.subscriptions().unwrap()),
            ["paparats", "kvetka", "fossfriends"]
        );
        let subs = s.subscribe("vitrazh").unwrap();
        assert_eq!(ids(&subs), ["paparats", "kvetka", "fossfriends", "vitrazh"]);
        assert_eq!(s.subscribe("vitrazh").unwrap().len(), 4, "idempotent");
        let subs = s.unsubscribe("kvetka").unwrap();
        assert_eq!(ids(&subs), ["paparats", "fossfriends", "vitrazh"]);
        let subs = s.subscribe("kvetka").unwrap();
        assert_eq!(ids(&subs).last(), Some(&"kvetka"), "re-follow goes last");
    }

    #[test]
    fn flags_need_a_subscription_and_reset_on_unfollow() {
        let s = seeded();
        let subs = s.set_subscription_paused("kvetka", true).unwrap();
        assert!(subs[1].paused);
        let subs = s.acknowledge_stale("fossfriends").unwrap();
        assert!(subs[2].stale_acknowledged);
        assert!(matches!(
            s.set_subscription_paused("vitrazh", true),
            Err(StorageError::NotFound(_))
        ));
        assert!(matches!(
            s.acknowledge_stale("vitrazh"),
            Err(StorageError::NotFound(_))
        ));
        s.unsubscribe("kvetka").unwrap();
        let subs = s.subscribe("kvetka").unwrap();
        assert!(!subs.last().unwrap().paused);
    }

    #[test]
    fn sync_dates() {
        let s = seeded();
        assert!(s.channel_sync_dates().unwrap().is_empty());
        s.set_channel_synced("kvetka", &"2026-09-15".into())
            .unwrap();
        s.set_channel_synced("kvetka", &"2026-09-16".into())
            .unwrap();
        let dates = s.channel_sync_dates().unwrap();
        assert_eq!(dates.get("kvetka").map(String::as_str), Some("2026-09-16"));
    }

    #[test]
    fn custom_channels_and_unsigned_approvals_round_trip() {
        let s = seeded();
        let info: ChannelInfo = serde_json::from_value(serde_json::json!({
            "id": "indie",
            "name": "Indie Tools",
            "kind": "developer",
            "trust": "community",
            "author": "Alex",
            "addr": "indie.example/channel",
            "handle": "@indie",
            "tint": "#2a9d8f",
            "mono": "IT",
            "subscribers": 0,
            "synced": null,
            "files": "author",
            "support": "indie.example/issues",
            "desc": { "en": "Tools", "be": "Інструменты", "ru": "Инструменты" },
            "reviewed": null,
            "outage": null
        }))
        .unwrap();
        let entry = StoredCustomChannel {
            channel_id: "indie".into(),
            manifest_url: "https://indie.example/releases.json".into(),
            info,
        };
        s.save_custom_channel(&entry).unwrap();
        assert_eq!(s.custom_channels().unwrap(), vec![entry]);
        s.remove_custom_channel("indie").unwrap();
        assert!(s.custom_channels().unwrap().is_empty());

        let hash = "ab".repeat(32);
        assert!(
            !s.is_unsigned_approved("tool", "indie", "1.0.0", &hash)
                .unwrap()
        );
        s.approve_unsigned("tool", "indie", "1.0.0", &hash).unwrap();
        assert!(
            s.is_unsigned_approved("tool", "indie", "1.0.0", &hash)
                .unwrap()
        );
        assert!(
            !s.is_unsigned_approved("tool", "indie", "1.0.1", &hash)
                .unwrap()
        );
        assert!(
            !s.is_unsigned_approved("tool", "other", "1.0.0", &hash)
                .unwrap()
        );
    }
}
