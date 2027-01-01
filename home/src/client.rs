use anyhow::{bail, Context, Result};
use reader_core::config::HomeServer;
use reader_core::rules::{RuleSync, SharedRules};
use reader_core::{Feed, FeedSource, StateChanges, Story};
use reqwest::blocking::{Client, RequestBuilder};
use std::collections::HashSet;
use std::time::Duration;

use crate::server::ActionItem;

/// Der eigene Homeserver als Quelle.
pub struct HomeClient {
    http: Client,
    base: String,
    token: String,
}

impl HomeClient {
    pub fn new(cfg: &HomeServer) -> Result<Self> {
        Ok(Self {
            http: Client::builder().timeout(Duration::from_secs(60)).build()?,
            base: cfg.url.trim_end_matches('/').to_string(),
            token: cfg.token.clone(),
        })
    }

    fn req(&self, rb: RequestBuilder) -> Result<reqwest::blocking::Response> {
        let resp = rb.bearer_auth(&self.token).send()?;
        match resp.status() {
            s if s.is_success() => Ok(resp),
            reqwest::StatusCode::UNAUTHORIZED => bail!("Homeserver lehnt den Token ab – Token in der Config prüfen"),
            s => bail!("Homeserver antwortet mit {s}"),
        }
    }

    /// Schneller Erreichbarkeitstest, damit ein abgeschalteter Server den
    /// Sync nicht lange aufhält.
    pub fn ping(&self) -> Result<()> {
        self.req(self.http.get(format!("{}/api/health", self.base)).timeout(Duration::from_secs(3)))
            .context("Homeserver nicht erreichbar")?;
        Ok(())
    }

    /// Gibt einen Volltext weiter, den der Server selbst nicht laden kann.
    pub fn push_full_text(&self, id: &str, html: &str) -> Result<()> {
        let body = serde_json::json!({ "id": id, "html": html });
        self.req(self.http.post(format!("{}/api/full_text", self.base)).json(&body))?;
        Ok(())
    }

    fn post_actions(&self, items: Vec<ActionItem>) -> Result<()> {
        self.req(self.http.post(format!("{}/api/actions", self.base)).json(&items))?;
        Ok(())
    }
}

impl FeedSource for HomeClient {
    fn name(&self) -> &'static str {
        "Homeserver"
    }

    fn auto_marks_old_as_read(&self) -> bool {
        false
    }

    fn stars_by_rules(&self) -> bool {
        true
    }

    fn fetch_feeds(&mut self) -> Result<Vec<Feed>> {
        Ok(self.req(self.http.get(format!("{}/api/feeds", self.base)))?.json()?)
    }

    fn fetch_stories_since(&mut self, _feed_ids: &[String], since: i64) -> Result<Vec<Story>> {
        let rb = self.http.get(format!("{}/api/stories", self.base)).query(&[("since", since)]);
        Ok(self.req(rb)?.json()?)
    }

    fn fetch_missing(&mut self, known: &HashSet<String>, since: i64) -> Result<Vec<Story>> {
        let rb = self.http.get(format!("{}/api/unread", self.base)).query(&[("since", since)]);
        let resp = rb.bearer_auth(&self.token).send()?;
        // Ein älterer Homeserver kennt die Abfrage noch nicht.
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        let unread: Vec<String> = resp.error_for_status()?.json()?;
        let missing: Vec<String> = unread.into_iter().filter(|id| !known.contains(id)).collect();
        let mut out: Vec<Story> = Vec::new();
        for ids in missing.chunks(200) {
            let rb = self.http.post(format!("{}/api/stories", self.base)).json(ids);
            out.extend(self.req(rb)?.json::<Vec<Story>>()?);
        }
        Ok(out)
    }

    fn fetch_state_changes(&mut self, cursor: Option<i64>, _unread: &[String]) -> Result<StateChanges> {
        let mut rb = self.http.get(format!("{}/api/changes", self.base));
        if let Some(cursor) = cursor {
            rb = rb.query(&[("after", cursor)]);
        }
        let resp = rb.bearer_auth(&self.token).send()?;
        // Ein älterer Homeserver kennt die Abfrage noch nicht.
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(StateChanges::default());
        }
        Ok(resp.error_for_status()?.json()?)
    }

    fn sync_rules(&mut self, local: &RuleSync) -> Result<Option<SharedRules>> {
        let rb = self.http.post(format!("{}/api/rules", self.base)).json(local);
        let resp = rb.bearer_auth(&self.token).send()?;
        // Ein älterer Homeserver kennt den Abgleich noch nicht.
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(resp.error_for_status()?.json()?))
    }

    fn mark_read(&mut self, story_ids: &[String]) -> Result<()> {
        self.post_actions(story_ids.iter().map(|id| ActionItem { id: id.clone(), action: "read".into() }).collect())
    }

    fn mark_unread(&mut self, story_id: &str) -> Result<()> {
        self.post_actions(vec![ActionItem { id: story_id.into(), action: "unread".into() }])
    }

    fn set_starred(&mut self, story_id: &str, starred: bool) -> Result<()> {
        let action = if starred { "star" } else { "unstar" };
        self.post_actions(vec![ActionItem { id: story_id.into(), action: action.into() }])
    }
}
