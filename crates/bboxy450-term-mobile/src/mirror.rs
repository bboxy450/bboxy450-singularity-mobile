// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

//! One selected, read-only feed per paired desktop. Receipts outlive selection.
use super::{Inbox, Question, Seat, Step};
use crate::link::{Outgoing, op_id};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct Route {
    pub machine: String,
    pub swarm: String,
}

// Only the original read-only status query survives a dropped answer receipt.
pub(super) struct Pending {
    query: Value,
    due: Option<Instant>,
    delay: Duration,
}

#[derive(Default)]
pub(super) struct Mirror {
    pub desktop: String,
    pub session: String,
    epoch: Value,
    pub swarm_name: String,
    pub updated: Option<Instant>,
    pub routes: Vec<Route>,
    pub selected: Option<Route>,
    pub node: String,
    pub seats: Vec<Seat>,
    pub questions: Vec<Question>,
    pub lines: Vec<String>,
    pub live: bool,
    pub state: String,
    cursor: Option<String>,
    requests: HashMap<String, (Instant, Value)>,
    pub(super) outstanding: HashMap<String, Pending>,
    next_refresh: Option<Instant>,
    staging: Vec<Value>,
    bytes: usize,
}

impl Mirror {
    fn clear(&mut self) {
        self.requests.retain(|_, (_, r)| {
            matches!(r["method"].as_str(), Some("routes" | "status" | "answer"))
        });
        self.live = false;
        self.epoch = Value::Null;
        self.seats.clear();
        self.questions.clear();
        self.staging.clear();
        self.bytes = 0;
        self.lines.clear();
        self.cursor = None;
    }

    pub fn disconnect(&mut self) {
        self.clear();
        self.requests.clear();
        self.session.clear();
        self.routes.clear();
        self.state = "stale".into();
    }

    pub fn stop(&mut self) {
        self.requests.retain(|_, (_, r)| r["method"] != "follow");
        self.lines.clear();
        self.cursor = None;
    }

    fn target(&self, method: &str) -> Value {
        let route = self.selected.as_ref().unwrap();
        let mut r = json!({"method":method,"machine":route.machine,"swarm":route.swarm});
        if !self.node.is_empty() {
            r["node"] = json!(self.node);
        }
        r
    }

    fn send(&mut self, mut r: Value, out: &mut Vec<Outgoing>) {
        let id = op_id();
        r["id"] = json!(id);
        out.push(Outgoing::Mirror(r.clone()));
        r.as_object_mut().unwrap().remove("reply");
        self.requests.insert(id, (Instant::now(), r));
    }

    pub fn answer(&mut self, mut fields: Value, out: &mut Vec<Outgoing>) {
        let mut r = self.target("answer");
        let op = fields["op_id"].as_str().unwrap().to_owned();
        let mut status = self.target("status");
        status["op_id"] = json!(op);
        self.outstanding.insert(
            op,
            Pending {
                query: status,
                due: None,
                delay: Duration::from_secs(2),
            },
        );
        r.as_object_mut()
            .unwrap()
            .append(fields.as_object_mut().unwrap());
        self.send(r, out);
    }
}

impl Inbox {
    pub(super) fn attach(&mut self, session: String, desktop: String) {
        let m = &mut self.mirror;
        m.disconnect();
        m.desktop = desktop;
        m.session = session;
        m.next_refresh = None;
        for pending in m.outstanding.values_mut() {
            pending.due = Some(Instant::now());
        }
        self.refresh();
    }

    pub(super) fn select(&mut self, route: Option<Route>) {
        self.hide_follow();
        let m = &mut self.mirror;
        if m.session.is_empty() || route.as_ref().is_some_and(|r| !m.routes.contains(r)) {
            return;
        }
        m.clear();
        m.selected = route;
        m.node.clear();
        m.swarm_name.clear();
        m.updated = None;
        m.session = op_id();
        m.state = "connecting".into();
        self.focus = None;
        self.compose = None;
        if m.selected.is_some() {
            m.send(m.target("summary"), &mut self.outbox);
        }
    }

    pub(super) fn refresh(&mut self) {
        let m = &mut self.mirror;
        if m.session.is_empty() {
            return;
        }
        let expired: Vec<_> = m
            .requests
            .iter()
            .filter(|(_, (at, _))| at.elapsed() > Duration::from_secs(15))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.mirrored(json!({"id":id,"error":"timeout"}));
            self.mirror.next_refresh = None;
        }
        let m = &mut self.mirror;
        let mut lookups = Vec::new();
        for pending in m.outstanding.values_mut() {
            if pending.due.is_some_and(|due| due <= Instant::now()) {
                pending.due = None;
                lookups.push(pending.query.clone());
            }
        }
        for query in lookups {
            m.send(query, &mut self.outbox);
        }
        if m.next_refresh.is_none_or(|at| Instant::now() >= at)
            && !m.requests.values().any(|(_, r)| {
                matches!(
                    r["method"].as_str(),
                    Some("routes" | "summary" | "questions")
                )
            })
        {
            m.next_refresh = Some(Instant::now() + Duration::from_secs(5));
            m.send(json!({"method":"routes"}), &mut self.outbox);
        }
        if m.live
            && let Some(Step::Follow(seat, generation, _)) = &self.sheet
            && !m.requests.values().any(|(_, r)| r["method"] == "follow")
        {
            let mut r = m.target("follow");
            r["seat"] = json!(seat);
            r["generation"] = json!(generation);
            if let Some(cursor) = &m.cursor {
                r["cursor"] = json!(cursor);
            }
            m.send(r, &mut self.outbox);
        }
    }

    pub(super) fn mirrored(&mut self, v: Value) {
        let m = &mut self.mirror;
        let Some((_, r)) = v["id"].as_str().and_then(|id| m.requests.remove(id)) else {
            return;
        };
        let method = r["method"].as_str().unwrap();
        let valid = v["desktop"] == m.desktop
            && v.get("error").is_none()
            && v["stale"] != true
            && (method == "routes"
                || (v["stale"] == false
                    && v["machine"] == r["machine"]
                    && v["swarm"] == r["swarm"]
                    && v["node"].as_str().is_some_and(|n| !n.is_empty())
                    && (r["node"].is_null() || v["node"] == r["node"])));
        let reason = || {
            let detail = v["error"].as_str().unwrap_or("invalid or stale reply");
            let detail: String = detail
                .chars()
                .filter(|c| !c.is_control())
                .take(72)
                .collect();
            let retry = if method == "answer" || method == "status" {
                "checking status"
            } else {
                "retrying"
            };
            format!("{method} · {detail} · {retry}")
        };
        if matches!(method, "answer" | "status") {
            let op = r["op_id"].as_str().unwrap();
            let status = if valid && v["op_id"] == op {
                v["result"]["status"]
                    .as_str()
                    .or_else(|| v["result"].as_str())
            } else {
                None
            };
            if let Some(key) = self.pending.get(op) {
                self.answers
                    .insert(key.clone(), json!(status.unwrap_or("unknown")));
            }
            if matches!(status, None | Some("unknown" | "pending" | "in_progress")) {
                if let Some(pending) = m.outstanding.get_mut(op) {
                    let delay = if method == "answer" {
                        Duration::ZERO
                    } else {
                        pending.delay
                    };
                    pending.due = Some(Instant::now() + delay);
                    if method == "status" {
                        pending.delay = (delay * 2).min(Duration::from_secs(30));
                    }
                }
            } else {
                m.outstanding.remove(op);
                self.pending.remove(op);
            }
            let detail = status.map(str::to_owned).unwrap_or_else(reason);
            self.notice = Some((
                format!("{} · {}", r["machine"].as_str().unwrap(), detail),
                status != Some("applied"),
            ));
            if valid
                || m.selected
                    .as_ref()
                    .is_none_or(|s| r["machine"] != s.machine || r["swarm"] != s.swarm)
                || r["node"] != m.node
            {
                return;
            }
        }
        if !valid || self.page(method, &r, &v).is_err() {
            let m = &mut self.mirror;
            m.clear();
            m.state = format!("stale · {}", reason());
            m.session = op_id();
            self.hide_follow();
        }
    }

    fn page(&mut self, method: &str, r: &Value, v: &Value) -> Result<(), ()> {
        let m = &mut self.mirror;
        if method == "routes" {
            m.routes = serde_json::from_value(v["routes"].clone()).map_err(|_| ())?;
            if m.selected.is_none() {
                m.state.clear();
            }
            if let Some(route) = &m.selected {
                if !m.routes.contains(route) {
                    return Err(());
                }
                if !m
                    .requests
                    .values()
                    .any(|(_, r)| matches!(r["method"].as_str(), Some("summary" | "questions")))
                {
                    m.send(m.target("summary"), &mut self.outbox);
                }
            }
            return Ok(());
        }
        if method == "follow" {
            if r["seat"] != v["seat"] || r["generation"] != v["generation"] {
                return Err(());
            }
            let cursor = v["cursor"].as_str().ok_or(())?;
            let reset = v["reset"].as_bool().ok_or(())?;
            if reset {
                m.lines.clear();
            } else if r["cursor"] == cursor {
                return Ok(());
            }
            let lines: Vec<String> = serde_json::from_value(v["lines"].clone()).map_err(|_| ())?;
            m.lines.extend(lines);
            m.lines.drain(..m.lines.len().saturating_sub(128));
            m.cursor = Some(cursor.into());
            return Ok(());
        }
        let summary = method == "summary";
        if summary {
            if !m.epoch.is_null() && v["epoch"] != m.epoch {
                return Err(());
            }
            m.epoch = v["epoch"].clone();
            if let Some(swarm) = v["swarms"]
                .as_array()
                .and_then(|rows| rows.iter().find(|s| s["id"] == r["swarm"]))
                && let Some(name) = swarm["name"].as_str()
            {
                m.swarm_name = name.into();
            }
        }
        let rows = v[if summary { "seats" } else { "questions" }]
            .as_array()
            .ok_or(())?;
        m.bytes += v.to_string().len();
        if m.bytes > 1 << 20 || rows.len() > 128 {
            return Err(());
        }
        m.node = v["node"].as_str().ok_or(())?.into();
        for row in rows {
            if row["swarm"] != r["swarm"] {
                return Err(());
            }
            let mut row = row.clone();
            if row["abbreviated"] == true {
                if summary {
                    row["name"] = json!(format!("abbreviated · {}", row["id"].as_str().ok_or(())?));
                } else {
                    row["message"] =
                        json!(format!("Abbreviated · {}", row["item"].as_str().ok_or(())?));
                    row["role"] = json!("Open on desktop");
                    row["kind"] = json!("question");
                    row["schema"] = Value::Null;
                }
            }
            m.staging.push(row);
        }
        if !v["next"].is_null() && !v["next"].is_string() {
            return Err(());
        }
        if let Some(next) = v["next"].as_str() {
            if next.is_empty() || r["cursor"] == next {
                return Err(());
            }
            let mut request = m.target(method);
            request["cursor"] = json!(next);
            m.send(request, &mut self.outbox);
            return Ok(());
        }
        let rows = Value::Array(std::mem::take(&mut m.staging));
        m.bytes = 0;
        if summary {
            m.seats = serde_json::from_value(rows).map_err(|_| ())?;
            if let Some(Step::Follow(id, generation, _)) = &self.sheet
                && !m
                    .seats
                    .iter()
                    .any(|s| s.id == *id && s.generation == *generation)
            {
                m.stop();
                self.sheet = None;
            }
            m.send(m.target("questions"), &mut self.outbox);
        } else {
            m.questions = serde_json::from_value(rows).map_err(|_| ())?;
            for q in &mut m.questions {
                q.node = format!("{} · {}", m.selected.as_ref().unwrap().machine, m.node);
                q.remote = Some(format!(
                    "mirror:{}:{}:{}:{}:{}",
                    m.node, r["swarm"], q.seat, q.generation, q.item
                ));
            }
            m.live = true;
            m.updated = Some(Instant::now());
            m.state = "live".into();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        inbox::{Action, Card},
        link::Incoming,
    };

    fn take(ui: &mut Inbox, method: &str) -> Value {
        let index = ui
            .outbox
            .iter()
            .position(|o| matches!(o,Outgoing::Mirror(v) if v["method"]==method))
            .expect(method);
        let Outgoing::Mirror(r) = ui.outbox.remove(index) else {
            unreachable!()
        };
        r
    }

    fn deliver(ui: &mut Inbox, r: &Value, mut body: Value) {
        for key in ["id", "machine", "swarm", "seat", "generation", "op_id"] {
            body[key] = r[key].clone();
        }
        body["node"] = json!("alpha");
        body["desktop"] = json!("pin");
        body["stale"] = json!(false);
        ui.receive(Incoming::Mirror(body));
    }

    fn opened() -> Inbox {
        let mut ui = Inbox::paired("desktop");
        ui.receive(Incoming::Status("Connected to desktop".into()));
        ui.receive(Incoming::Attached(op_id(), "pin".into()));
        let routes = take(&mut ui, "routes");
        deliver(
            &mut ui,
            &routes,
            json!({"routes":[{"machine":"a","swarm":"w"},{"machine":"b","swarm":"w"}]}),
        );
        assert!(ui.outbox.is_empty());
        ui.act(Action::Select(Some(ui.mirror.routes[0].clone())));
        let r = take(&mut ui, "summary");
        assert!(r.get("node").is_none());
        deliver(
            &mut ui,
            &r,
            json!({"seats":[{"id":"s","name":"Atlas","generation":1,"rich":true,"swarm":"w"}],"next":"p2"}),
        );
        assert!(ui.mirror.seats.is_empty());
        let r = take(&mut ui, "summary");
        assert_eq!(r["node"], "alpha");
        assert_eq!(r["cursor"], "p2");
        deliver(
            &mut ui,
            &r,
            json!({"seats":[{"id":"short","generation":1,"swarm":"w","abbreviated":true}],"next":null}),
        );
        let r = take(&mut ui, "questions");
        deliver(
            &mut ui,
            &r,
            json!({"questions":[{"item":"q","generation":1,"seat":"s","swarm":"w","role":"Executor","message":"Yes?","kind":"question","schema":{"type":"boolean"}}],"next":"q2"}),
        );
        let r = take(&mut ui, "questions");
        assert_eq!(r["cursor"], "q2");
        deliver(
            &mut ui,
            &r,
            json!({"questions":[{"item":"long","generation":1,"seat":"s","swarm":"w","abbreviated":true}],"next":null}),
        );
        assert_eq!(ui.mirror.questions.len(), 2);
        assert_eq!(ui.mirror.seats.len(), 2);
        assert!(ui.mirror.live);
        ui
    }

    fn action(ui: &Inbox) -> Action {
        let i = ui
            .cards()
            .position(|c| matches!(c,Card::Question(q) if q.remote.is_some()))
            .unwrap();
        Action::Bound(
            ui.mirror.session.clone(),
            ui.key(i).unwrap(),
            Box::new(Action::Answer(i, json!(true))),
        )
    }

    #[test]
    fn mirror_tap_cannot_move_to_another_desktop_or_a_local_question() {
        use crate::inbox::Rect;
        let mut ui = opened();
        let screen = Rect::new(0., 0., 390., 1600.);
        let frame = ui.layout(screen, screen);
        frame.draw.validate().unwrap();
        let tap = frame
            .controls
            .into_iter()
            .find_map(|(_, a)| match a {
                Action::Bound(_, _, ref inner) if matches!(**inner, Action::Answer(..)) => Some(a),
                _ => None,
            })
            .unwrap();
        let mut second = opened();
        second.act(tap.clone());
        assert!(second.outbox.is_empty());
        ui.receive(Incoming::Questions(vec![
            json!({"seat":"s","item":"q","generation":1,
            "role":"Executor","message":"Local?","kind":"question","schema":{"type":"boolean"}}),
        ]));
        ui.act(tap);
        assert!(ui.outbox.is_empty());
        ui.act(Action::Answer(1, json!(true)));
        assert!(matches!(ui.outbox.as_slice(),[Outgoing::Answer{item,..}] if item=="q"));
        assert_eq!(ui.answers["q"], "pending");
        ui.receive(Incoming::Status("desktop unreachable · timeout".into()));
        assert_eq!(ui.answers["q"], "unknown");
        assert!(ui.outbox.is_empty());
    }

    #[test]
    fn mirror_reconnect_queries_only_the_original_operation() {
        let mut ui = opened();
        let tap = action(&ui);
        ui.preview();
        ui.act(tap.clone());
        assert!(ui.outbox.is_empty());
        ui.act(Action::Confirm);
        ui.act(tap.clone());
        ui.act(tap.clone());
        let answer = take(&mut ui, "answer");
        assert_eq!(answer["node"], "alpha");
        assert_eq!(answer["reply"], true);
        assert_eq!(answer["item"], "q");
        assert!(ui.outbox.is_empty());
        let key = ui.mirror.questions[0].key().to_owned();
        assert_eq!(ui.answers[&key], "pending");
        ui.act(Action::Select(Some(ui.mirror.routes[1].clone())));
        ui.receive(Incoming::Status("unreachable".into()));
        ui.receive(Incoming::Attached(op_id(), "pin".into()));
        ui.act(tap);
        let query = take(&mut ui, "status");
        assert_eq!(query["machine"], "a");
        assert_eq!(query["op_id"], answer["op_id"]);
        assert_eq!(query["node"], answer["node"]);
        assert!(query.get("reply").is_none());
        assert!(
            ui.outbox
                .iter()
                .all(|o| matches!(o,Outgoing::Mirror(v) if v["method"]=="routes"))
        );
        deliver(&mut ui, &answer, json!({"result":{"status":"applied"}}));
        assert_eq!(ui.answers[&key], "unknown");
        deliver(
            &mut ui,
            &query,
            json!({"result":{"status":"already_answered"}}),
        );
        assert_eq!(ui.answers[&key], "already_answered");
        assert!(ui.pending.is_empty());
    }

    #[test]
    fn mirror_timeout_and_wrong_node_do_not_confirm() {
        let mut ui = opened();
        ui.act(action(&ui));
        let answer = take(&mut ui, "answer");
        ui.mirror
            .requests
            .get_mut(answer["id"].as_str().unwrap())
            .unwrap()
            .0 -= Duration::from_secs(16);
        ui.refresh();
        assert!(!ui.mirror.live);
        let status = take(&mut ui, "status");
        assert_eq!(status["op_id"], answer["op_id"]);
        ui.mirrored(json!({"id":status["id"],"op_id":answer["op_id"],"machine":"a","swarm":"w","node":"other","desktop":"pin","stale":false,"result":{"status":"applied"}}));
        assert!(ui.answers.values().all(|v| v == "unknown"));
        assert!(ui.mirror.questions.is_empty());
    }

    #[test]
    fn heartbeat_retries_only_status_and_caps_errors_and_delay() {
        let mut ui = opened();
        ui.act(action(&ui));
        let answer = take(&mut ui, "answer");
        let op = answer["op_id"].as_str().unwrap();
        ui.mirrored(
            json!({"id":answer["id"], "error":format!("scope denied\n{}", "x".repeat(200))}),
        );
        assert!(ui.mirror.state.contains("scope denied"));
        assert!(!ui.mirror.state.contains('\n'));
        assert!(ui.mirror.state.chars().count() < 110);
        ui.refresh();
        for seconds in [2, 4, 8, 16, 30, 30] {
            let query = take(&mut ui, "status");
            assert_eq!(query["op_id"], op);
            assert_eq!(query["node"], "alpha");
            assert!(query.get("reply").is_none());
            let before = Instant::now();
            deliver(&mut ui, &query, json!({"result":{"status":"unknown"}}));
            let due = ui.mirror.outstanding[op].due.unwrap();
            assert!(
                (before + Duration::from_secs(seconds)
                    ..=Instant::now() + Duration::from_secs(seconds))
                    .contains(&due)
            );
            ui.refresh();
            assert!(ui.outbox.is_empty());
            ui.mirror.outstanding.get_mut(op).unwrap().due = Some(Instant::now());
            ui.refresh();
        }
        let final_query = take(&mut ui, "status");
        deliver(
            &mut ui,
            &final_query,
            json!({"result":{"status":"applied"}}),
        );
        ui.refresh();
        assert!(ui.mirror.outstanding.is_empty() && ui.outbox.is_empty());
    }

    #[test]
    fn mirror_follow_is_read_only_visible_and_generation_bound() {
        let mut ui = opened();
        let follow = ui
            .cards()
            .find_map(|c| match c {
                Card::Button(_, a @ Action::Menu(Step::Follow(..))) => Some(a),
                _ => None,
            })
            .unwrap();
        ui.act(follow);
        let r = take(&mut ui, "follow");
        assert_eq!(r["seat"], "s");
        assert_eq!(r["generation"], 1);
        assert!(ui.open.is_none());
        deliver(
            &mut ui,
            &r,
            json!({"lines":["first"],"reset":true,"cursor":"x"}),
        );
        ui.refresh();
        let r = take(&mut ui, "follow");
        assert_eq!(r["cursor"], "x");
        deliver(
            &mut ui,
            &r,
            json!({"lines":["first"],"reset":false,"cursor":"x"}),
        );
        assert_eq!(ui.mirror.lines, ["first"]);
        ui.refresh();
        let r = take(&mut ui, "follow");
        ui.hide_follow();
        deliver(
            &mut ui,
            &r,
            json!({"lines":["late"],"reset":true,"cursor":"y"}),
        );
        ui.refresh();
        assert!(ui.mirror.lines.is_empty());
        assert!(ui.outbox.is_empty());
    }
}
