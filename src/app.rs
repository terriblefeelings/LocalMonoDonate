use crate::model::*;
use crate::mono;
use serde_json::json;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Bits bought on the sound-alerts page carry their nickname in the payment comment
/// ("... <code> | name: <nick>"). Every bit is counted as "<nick> SA", or "Анонім SA"
/// when no nickname was given.
/// Provider name for the media part of a StreamElements message.
fn media_label(url: &str, ytid: &str) -> &'static str {
    if !ytid.is_empty() { return "YouTube"; }
    let u = url.to_ascii_lowercase();
    if u.contains("tiktok") { "TikTok" }
    else if u.contains("instagram") { "Instagram" }
    else if u.contains("twitch") { "Twitch" }
    else if u.contains("reddit") { "Reddit" }
    else if u.contains("x.com") || u.contains("twitter") { "X" }
    else if u.contains("youtu") { "YouTube" }
    else { "Media" }
}

/// StreamElements message: "Message | SoundAlert: NAME | YouTube: LINK".
pub fn se_message(message: &str, media: &str, ytid: &str, sound: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !sound.is_empty() { parts.push(format!("SoundAlert: {}", sound)); }
    let link = if !ytid.is_empty() { format!("https://youtu.be/{}", ytid) } else { media.to_string() };
    if !link.is_empty() { parts.push(format!("{}: {}", media_label(&link, ytid), link)); }
    if parts.is_empty() { message.to_string() } else { format!("{} | {}", message, parts.join(" | ")) }
}
fn bit_display_name(comment: &str) -> String {
    if let Some(pos) = comment.find("name:") {
        let nick = comment[pos + 5..].split('|').next().unwrap_or("").trim();
        if !nick.is_empty() { return format!("{} SA", nick); }
    }
    "Анонім SA".to_string()
}

/// Our payment comment is `<prefix> [FLAGS] <12-char code>`. Strip that part so a
/// raw code can never be shown as the donor's message; anything after it is kept.
fn strip_donate_code(comment: &str) -> String {
    let lc = comment.to_lowercase();
    let Some(i) = lc.find(&DONATE_PREFIX.to_lowercase()) else { return comment.trim().to_string(); };
    let mut rest = comment[i + DONATE_PREFIX.len()..].trim_start().to_string();
    // flags token (A / M / SA)
    if let Some(tok) = rest.split_whitespace().next() {
        if tok.len() <= 4 && tok.chars().all(|c| matches!(c, 'A' | 'M' | 'S')) {
            rest = rest[tok.len()..].trim_start().to_string();
        }
    }
    // the code itself
    if let Some(tok) = rest.split_whitespace().next() {
        if tok.chars().count() == 12 && tok.chars().all(|c| c.is_ascii_alphanumeric()) {
            rest = rest[tok.len()..].trim_start().to_string();
        }
    }
    rest.trim().to_string()
}

/// The only match allowed: the comment contains a code this app issued for this jar
/// AND the paid amount equals the amount chosen on the form. A token from another
/// service, a re-used code paid with a different amount, or any direct jar payment
/// never matches.
fn pending_by_code(pending: &[Pending], comment_lc: &str, amount: f64) -> Option<usize> {
    pending.iter().position(|p| {
        !p.code.is_empty()
            && comment_lc.contains(&p.code.to_lowercase())
            && (p.amount - amount).abs() < 0.01
    })
}

/// Match a single-use deck-order token (and its exact amount) in a payment comment.
fn find_bit_order(orders: &[BitOrder], comment: &str, amount: f64) -> Option<usize> {
    let lc = comment.to_lowercase();
    orders.iter().position(|o| {
        !o.code.is_empty()
            && lc.contains(&o.code.to_lowercase())
            && (o.amount - amount).abs() < 0.005
    })
}
#[cfg(test)]
mod bit_name_tests {
    use super::*;

    #[test]
    fn bits_use_the_nickname_from_the_comment_with_sa_suffix() {
        assert_eq!(bit_display_name("донат сповіщення abc123 | name: goodfeelings"), "goodfeelings SA");
        assert_eq!(bit_display_name("донат сповіщення abc123"), "Анонім SA");
        assert_eq!(bit_display_name("| name:   "), "Анонім SA");
    }

    #[test]
    fn only_a_matching_code_counts_as_our_donation() {
        let p = |code: &str, amount: f64| Pending {
            code: code.into(), amount, name: String::new(), message: String::new(),
            youtube_id: String::new(), media_url: String::new(), voice: String::new(),
            bit: None, bits: Vec::new(), bits_mode: String::new(), pair: String::new(), created_at: 0,
        };
        let pending = vec![p("ABCDEFGH1234", 100.0), p("ZZZZZZZZ9999", 555.0)];
        let lc = |s: &str| s.to_lowercase();
        assert_eq!(pending_by_code(&pending, &lc("донат сповіщення ABCDEFGH1234"), 100.0), Some(0));
        assert_eq!(pending_by_code(&pending, &lc("донат сповіщення abcdefgh1234"), 100.0), Some(0));
        assert_eq!(pending_by_code(&pending, &lc("донат сповіщення ABCDEFGH1234"), 101.0), None); // changed amount
        assert_eq!(pending_by_code(&pending, &lc("донат сповіщення ABCDEFGH1234"), 99.0), None);
        assert_eq!(pending_by_code(&pending, &lc("привіт, на 100 грн"), 100.0), None);   // same amount only
        assert_eq!(pending_by_code(&pending, &lc("streamelements token 123"), 100.0), None);
        assert_eq!(pending_by_code(&pending, &lc(""), 100.0), None);
    }

    #[test]
    fn the_payment_code_never_becomes_the_message() {
        assert_eq!(strip_donate_code("донат сповіщення ABCDEFGH1234"), "");
        assert_eq!(strip_donate_code("донат сповіщення SA ABCDEFGH1234"), "");
        assert_eq!(strip_donate_code("донат сповіщення AMSA ABCDEFGH1234  привіт всім"), "привіт всім");
        assert_eq!(strip_donate_code("просто повідомлення"), "просто повідомлення");
        assert_eq!(strip_donate_code(""), "");
    }

    #[test]
    fn se_message_carries_the_real_link_and_sound_name() {
        assert_eq!(se_message("hi", "", "abc", ""), "hi | YouTube: https://youtu.be/abc");
        assert_eq!(se_message("hi", "https://www.tiktok.com/@x/video/1", "", "Airhorn"),
                   "hi | SoundAlert: Airhorn | TikTok: https://www.tiktok.com/@x/video/1");
        assert_eq!(se_message("hi", "", "", ""), "hi");
        assert_eq!(se_message("hi", "", "", "A, B"), "hi | SoundAlert: A, B");
    }

    #[test]
    fn bit_orders_match_the_token_and_the_paid_amount() {
        let one = Bit { slot: 0, label: "A".into(), code: "a".into(), price: 10.0, ..Default::default() };
        let orders = vec![
            BitOrder { code: "AbC123".into(), bits: vec![one], mode: "order".into(), amount: 10.0, created_at: 0 },
            BitOrder { code: "DeF456".into(), bits: vec![], mode: "adhd".into(), amount: 45.0, created_at: 0 },
            BitOrder { code: "CeNt789".into(), bits: vec![], mode: "single".into(), amount: 15.88, created_at: 0 },
        ];
        assert_eq!(find_bit_order(&orders, "донат сповіщення abc123 | name: Nick", 10.0), Some(0));
        assert_eq!(find_bit_order(&orders, "донат сповіщення ABC123", 10.5), None);   // changed amount
        assert_eq!(find_bit_order(&orders, "донат сповіщення abc123", 8.0), None);
        assert_eq!(find_bit_order(&orders, "донат сповіщення def456", 45.0), Some(1));
        assert_eq!(find_bit_order(&orders, "донат сповіщення cenT789", 15.88), Some(2));
        assert_eq!(find_bit_order(&orders, "донат сповіщення cenT789", 16.0), None);  // rounded price
        assert_eq!(find_bit_order(&orders, "manual donation", 10.0), None);
    }
}

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::OnceLock;

/// Donation events held back while the sound-alerts overlay plays the chosen clips.
struct PreAlert { data: serde_json::Value, at: i64 }
static PRE_ALERTS: OnceLock<Mutex<HashMap<String, PreAlert>>> = OnceLock::new();
static PRE_SEQ: AtomicU64 = AtomicU64::new(1);
static BITS_OVERLAY: AtomicI64 = AtomicI64::new(0);
fn pre_map() -> &'static Mutex<HashMap<String, PreAlert>> { PRE_ALERTS.get_or_init(|| Mutex::new(HashMap::new())) }

/// The sound-alerts overlay polls with `&o=bits`; that is how we know it is open.
pub fn mark_bits_overlay() { BITS_OVERLAY.store(now_ms(), Ordering::Relaxed); }
fn bits_overlay_alive() -> bool {
    let t = BITS_OVERLAY.load(Ordering::Relaxed);
    t > 0 && now_ms() - t < 5000
}

/// A donation with sound alerts plays its clips on the bits overlay first; the
/// donation alert is broadcast only after that overlay reports the clips finished.
/// With no bits overlay open the alert goes out immediately (and silently).
pub fn send_donation(ctx: &Ctx, data: serde_json::Value, bits: Vec<crate::model::Bit>, sound_mode: &str) {
    if bits.is_empty() || !bits_overlay_alive() {
        if !bits.is_empty() { log("bits overlay is not open, sending the alert without sound alerts"); }
        ctx.broadcast(json!({ "type": "donation", "data": data }));
        return;
    }
    let token = format!("snd-{}-{}", now_ms(), PRE_SEQ.fetch_add(1, Ordering::Relaxed));
    pre_map().lock().unwrap().insert(token.clone(), PreAlert { data, at: now_ms() });
    log(&format!("sound alerts pre-roll: {} clip(s) mode={}", bits.len(), sound_mode));
    ctx.broadcast(json!({ "type": "bits_pre", "data": {
        "token": token, "bits": bits, "mode": sound_mode } }));
}

pub fn pre_alert_done(ctx: &Ctx, token: &str) -> bool {
    let item = pre_map().lock().unwrap().remove(token);
    match item {
        Some(p) => { log("sounds pre-roll done, sending the donation"); ctx.broadcast(json!({ "type": "donation", "data": p.data })); true }
        None => { log("sounds pre-roll done for an unknown/expired token"); false }
    }
}

/// Safety net: if the bits overlay dies mid-play, do not lose the alert.
pub fn expire_pre_alerts(ctx: &Ctx) {
    let now = now_ms();
    let expired: Vec<PreAlert> = {
        let mut m = pre_map().lock().unwrap();
        let keys: Vec<String> = m.iter().filter(|(_, v)| now - v.at > 30000).map(|(k, _)| k.clone()).collect();
        keys.into_iter().filter_map(|k| m.remove(&k)).collect()
    };
    for p in expired { log("sounds pre-roll timed out, sending the donation"); ctx.broadcast(json!({ "type": "donation", "data": p.data })); }
}

pub struct Ctx {
    pub cfg: Mutex<Config>,
    pub state: Mutex<State>,
    pub events: Mutex<(u64, Vec<(u64, String)>)>, // (next id, recent events)
    pub watch_until: Mutex<i64>,
    pub watch_start: Mutex<i64>,
    pub cv: Condvar,
    pub paths: Paths,
}

impl Ctx {
    pub fn new(cfg: Config, paths: Paths) -> Arc<Ctx> {
        let mut state = load_state(&paths, &cfg.jars);
        // freeze a running countdown on startup — it only resumes on a manual Start
        if state.timer.running { state.timer.freeze(); write_state(&paths, &state); }
        Arc::new(Ctx {
            cfg: Mutex::new(cfg),
            state: Mutex::new(state),
            events: Mutex::new((1, Vec::new())),
            watch_until: Mutex::new(0),
            watch_start: Mutex::new(0),
            cv: Condvar::new(),
            paths,
        })
    }

    pub fn cfg(&self) -> Config { self.cfg.lock().unwrap().clone() }

    pub fn save(&self) {
        let mut st = self.state.lock().unwrap();
        // keep a fresh snapshot of the countdown so a close/reboot freezes at the right time
        if st.timer.running { let rem = st.timer.remaining(); st.timer.remaining_ms = rem; }
        write_state(&self.paths, &st);
    }

    pub fn broadcast(&self, event: serde_json::Value) {
        let frame = event.to_string();
        let mut ev = self.events.lock().unwrap();
        let id = ev.0;
        ev.0 += 1;
        ev.1.push((id, frame));
        if ev.1.len() > 100 { let n = ev.1.len() - 100; ev.1.drain(0..n); }
    }

    pub fn events_since(&self, since: u64) -> (Vec<String>, u64) {
        let ev = self.events.lock().unwrap();
        let items = ev.1.iter().filter(|(id, _)| *id >= since).map(|(_, s)| s.clone()).collect();
        (items, ev.0)
    }

    pub fn watch(&self, ms: i64) {
        let now = now_ms();
        *self.watch_start.lock().unwrap() = now;
        *self.watch_until.lock().unwrap() = now + ms;
        self.cv.notify_all();
    }
    pub fn stop_watch(&self) {
        *self.watch_until.lock().unwrap() = 0;
        self.cv.notify_all();
    }

    /// reflect config.jars in state (add/remove) after the user edits the setup page
    pub fn sync_jars(&self) {
        let codes = self.cfg().jars;
        let mut st = self.state.lock().unwrap();
        let mut out: Vec<JarState> = Vec::new();
        for c in &codes {
            if let Some(pos) = st.jars.iter().position(|j| j.code == *c) { out.push(st.jars.remove(pos)); }
            else { out.push(JarState { code: c.clone(), ..Default::default() }); }
        }
        st.jars = out;
        drop(st);
        self.save();
    }

    /// resolve title/balance/goal + internal account id for every configured jar
    pub fn refresh_jars(&self) -> Result<(), String> {
        let cfg = self.cfg();
        if cfg.token.is_empty() { return Ok(()); }
        let info = mono::client_info(&cfg.token)?;
        let mut st = self.state.lock().unwrap();
        for (i, j) in st.jars.iter_mut().enumerate() {
            // 3rd-party jar: never query the API for it (no account id => never polled)
            if !cfg.jar_mine.get(i).copied().unwrap_or(true) { continue; }
            if let Some(ji) = info.jars.iter().find(|x| {
                x.id == j.code
                    || x.send_id.as_deref().map(mono::short_send_id) == Some(j.code.clone())
            }) {
                j.title = ji.title.clone().unwrap_or_default();
                j.balance = ji.balance.unwrap_or(0);
                j.goal = ji.goal.unwrap_or(0);
                j.statement_account = ji.id.clone();
                j.currency = ji.currency_code.unwrap_or(980);
                j.updated_at = now_ms();
            }
        }
        drop(st);
        self.save();
        Ok(())
    }

    /// returns true when this was the live donation a form submission was waiting for
    fn handle_incoming(&self, i: usize, tx: &mono::StatementItem, quiet: bool) -> bool {
        let cfg = self.cfg();
        let uah = tx.amount as f64 / 100.0;
        let comment = [tx.comment.clone().unwrap_or_default(), tx.description.clone().unwrap_or_default()]
            .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let low = comment.to_lowercase();

        let mut st = self.state.lock().unwrap();
        let jar = &mut st.jars[i];
        let jar_code = jar.code.clone();
        let cur = crate::model::currency_symbol(jar.currency);
        let iso = crate::model::currency_iso(jar.currency);

        // public deck orders are single-use tokens, like donation pending codes
        if let Some(k) = find_bit_order(&jar.bit_orders, &comment, uah) {
            let order = jar.bit_orders.remove(k);
            let name = bit_display_name(&comment);
            let msg = "Нічого не написав".to_string();
            let labels = order.bits.iter().map(|b| b.label.clone()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
            let codes = order.bits.iter().map(|b| b.code.clone()).collect::<Vec<_>>().join(",");
            jar.history.insert(0, HistoryItem {
                id: tx.id.clone(), name: name.clone(), amount: uah, message: msg.clone(),
                youtube_id: String::new(), media_url: String::new(), bit_label: labels.clone(), bit_code: codes,
                matched: "bit".into(), code: if order.bits.len() == 1 { Some(order.bits[0].code.clone()) } else { None }, at: now_ms(),
            });
            jar.stats.count += 1; jar.stats.total += uah;
            if uah > jar.stats.biggest { jar.stats.biggest = uah; }
            drop(st);
            if order.bits.len() == 1 {
                if !quiet {
                    self.broadcast(json!({ "type": "bit", "data": {
                        "id": tx.id, "name": name, "amount": uah, "message": msg, "currency": cur, "bit": order.bits[0].clone() } }));
                }
            } else {
                let bits = order.bits.clone();
                if !quiet && !bits.is_empty() {
                    self.broadcast(json!({ "type": "bits_play", "data": {
                        "id": tx.id, "name": name, "amount": uah, "bits": bits, "mode": order.mode.clone() } }));
                }
            }
            if !quiet {
                log(&format!("[{}] bit order {} ({}) {:.0} from {}", jar_code, labels, order.mode, uah, name));
                crate::streamelements::spawn_tip(cfg.port, cfg.clone(), crate::streamelements::TipKind::SoundAlert, name.clone(), uah, iso.clone(), se_message(&msg, "", "", &labels));
            }
            self.timer_add_donation(uah, &name, quiet);
            if !quiet { self.auction_bid(&name, uah, "monobank"); }
            self.save();
            return false;
        }
        // only our own pending code may alert: no amount guess, no token from another service
        let idx = pending_by_code(&jar.pending, &low, uah);

        // resolve the alert payload (if any) plus the local history record
        let (name, message, youtube_id, media_url, kind, code, alert, voice, sound_bits, bit_label, bit_code, sound_mode) = if let Some(k) = idx {
            let p = jar.pending.remove(k);
            // the fallback-link twin is the same intent, never a second alert
            if !p.pair.is_empty() { jar.pending.retain(|x| x.code != p.pair); }
            let bits_all: Vec<crate::model::Bit> = if !p.bits.is_empty() { p.bits.clone() } else { p.bit.clone().into_iter().collect() };
            let sound_bits = bits_all.clone();
            let sound_mode = if p.bits_mode.is_empty() { cfg.bits_mode.clone() } else { p.bits_mode.clone() };
            let bit_label = bits_all.iter().map(|b| b.label.clone()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
            let bit_code = bits_all.iter().map(|b| b.code.clone()).collect::<Vec<_>>().join(",");
            let pname = if p.name.trim().is_empty() {
                if p.bit.is_some() || !p.bits.is_empty() { "Анонім SA".to_string() } else { "Анонім".to_string() }
            } else { p.name.trim().to_string() };
            let pmsg = if p.message.trim().is_empty() { "Нічого не написав".to_string() } else { p.message.clone() };
            (pname, pmsg, p.youtube_id, p.media_url, "code", Some(p.code), true, p.voice, sound_bits, bit_label, bit_code, sound_mode)
        } else {
            let name = "Анонім".to_string();
            // paid straight into the jar: keep it in history/stats, but never alert on it
            let clean = strip_donate_code(&comment);
            let raw: String = clean.chars().take(cfg.limits.message_max).collect();
            let msg = if raw.trim().is_empty() { format!("{} нічого не написав", name) } else { raw };
            // the raw payment comment (with our code) is kept in the log only
            if !comment.trim().is_empty() {
                log(&format!("[{}] unmatched payment comment: {}", jar_code, comment.chars().take(200).collect::<String>()));
            }
            (name, msg, String::new(), String::new(), "unmatched", None, false, String::new(), Vec::new(), String::new(), String::new(), String::new())
        };

        // every positive transaction is kept in the local history + stats, whether or not it alerts
        jar.history.insert(0, HistoryItem {
            id: tx.id.clone(), name: name.clone(), amount: uah, message: message.clone(),
            youtube_id: youtube_id.clone(), media_url: media_url.clone(), bit_label: bit_label.clone(), bit_code: bit_code.clone(), matched: kind.into(), code: code.clone(), at: now_ms(),
        });
        jar.stats.count += 1;
        jar.stats.total += uah;
        if uah > jar.stats.biggest { jar.stats.biggest = uah; }
        let no_pending = jar.pending.is_empty();
        drop(st);

        self.timer_add_donation(uah, &name, quiet);
        if !quiet { self.auction_bid(&name, uah, "monobank"); }
        if alert && !quiet {
            // synthesize the voice FIRST so the alert and the audio appear together
            let mut tts_url = String::new();
            if cfg.tts.enabled() {
                let money = format!("{:.0} {}", uah, cur);
                let money_text = pick_style(&cfg.notify.rules, uah).money_text;
                let spoken = crate::tts::spoken_text(&cfg.tts.read_mode, &name, &money, &message, &money_text);
                let allowed = cfg.tts.allowed_in(&cfg.tts.dir);
                let eff_voice = if cfg.tts.donor_picks() && !voice.is_empty() && allowed.contains(&voice) {
                    voice.clone()
                } else {
                    let d = cfg.tts.default_voice();
                    if d.is_empty() { allowed.first().cloned().unwrap_or_default() } else { d }
                };
                if !spoken.trim().is_empty() && !eff_voice.is_empty() {
                    let dir = self.paths.base.join("tts");
                    let _ = std::fs::create_dir_all(&dir);
                    let fname = format!("{}.wav", tx.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>());
                    if crate::tts::synth(&cfg.tts.dir, &eff_voice, &spoken, &dir.join(&fname), &cfg.tts.azure_key, &cfg.tts.azure_region, cfg.tts.speed).is_ok() {
                        tts_url = crate::model::tts_url(&cfg, &fname);
                    } else {
                        log("tts synth failed");
                    }
                }
            }
            crate::app::send_donation(self, json!({
                "id": tx.id, "name": name, "amount": uah, "message": message,
                "youtubeId": youtube_id, "mediaUrl": media_url, "matched": kind, "jar": jar_code, "currency": cur,
                "ttsUrl": tts_url }), sound_bits, &sound_mode);
            log(&format!("[{}] notification ({}) {:.0} UAH from {}", jar_code, kind, uah, name));
            // StreamElements: mirror the live donation as a tip so the SE alert box plays
            crate::streamelements::spawn_tip(cfg.port, cfg.clone(), crate::streamelements::TipKind::Donation, name.clone(), uah, iso.clone(), se_message(&message, &media_url, &youtube_id, &bit_label));
        }
        self.save();
        alert && !quiet && no_pending && kind == "code"
    }

    /// add marathon time for a jar donation (proportional: amount / per_amount * per_seconds)
    fn timer_add_donation(&self, amount: f64, name: &str, quiet: bool) {
        if quiet { return; } // historical backfill must not top up the live timer
        let cfg = self.cfg();
        if !cfg.features.timer || cfg.timer.per_amount <= 0.0 { return; }
        if amount < cfg.timer.min_donation { return; }
        let secs = (amount / cfg.timer.per_amount * cfg.timer.per_seconds).round() as i64;
        if secs <= 0 { return; }
        {
            let mut st = self.state.lock().unwrap();
            st.timer.add(secs * 1000);
            st.timer.money += amount;
            st.timer.push_log(TimerEvent { source: "monobank".into(), label: name.to_string(), amount, seconds: secs, at: now_ms() });
        }
        log(&format!("timer: +{}s from {} ({:.0})", secs, name, amount));
    }

    /// add a bid to the active auction (channel-point redemption or donation)
    pub fn auction_bid(&self, name: &str, amount: f64, source: &str) { self.auction_bid_full(name, amount, source, "", ""); }
    /// same, with the viewer input (lot) + redemption id for the merged AUC
    pub fn auction_bid_full(&self, name: &str, amount: f64, source: &str, user_input: &str, redemption_id: &str) {
        let cfg = self.cfg();
        let active = { let st = self.state.lock().unwrap(); st.auction.active };
        if amount < cfg.auction.min_bid { return; }
        {
            let mut st = self.state.lock().unwrap();
            if active { st.auction.add_bid(name, amount, source); } // legacy model (kept until removed)
            let _ = st.auc.intake(name, amount, user_input, source, redemption_id); // merged AUC
        }
        log(&format!("auction: bid {:.0} from {} ({})", amount, name, source));
        self.save();
    }

    /// returns true when every jar poll succeeded (or was legitimately skipped)
    pub fn poll_once(&self) -> bool {        let cfg = self.cfg();
        if cfg.token.is_empty() { return true; }
        let to = now_secs();

        let jobs: Vec<(usize, String, i64, bool)> = {
            let st = self.state.lock().unwrap();
            st.jars.iter().enumerate().filter_map(|(i, j)| {
                if j.statement_account.is_empty() { None }
                else {
                    // first poll for a jar pulls the last 30 days so older donations reach the local history;
                    // those are recorded silently (no overlay) — only live donations alert
                    let quiet = !j.backfilled;
                    let from = if quiet { to - 30 * 86_400 }
                               else if j.last_ts > 0 { j.last_ts - 5 }
                               else { to - 600 };
                    Some((i, j.statement_account.clone(), from, quiet))
                }
            }).collect()
        };

        let mut ok = true;
        for (i, acct, from, quiet) in jobs {
            if to <= from { continue; }
            match mono::statement(&acct, &cfg.token, from, to) {
                Ok(items) => {
                    let mut fresh: Vec<mono::StatementItem> = items.into_iter()
                        .filter(|t| !self.state.lock().unwrap().jars[i].seen.contains(&t.id))
                        .collect();
                    fresh.sort_by_key(|t| t.time);
                    let mut fetched = false;
                    for tx in fresh {
                        self.state.lock().unwrap().jars[i].seen.push(tx.id.clone());
                        if tx.amount > 0 && self.handle_incoming(i, &tx, quiet) { fetched = true; }
                    }
                    // the QR/stat widgets need the post-donation jar balance: refresh now and
                    // only then stop the 10-minute watch instead of waiting for the idle interval
                    if fetched && self.refresh_jars().is_ok() { self.stop_watch(); }
                    let ttl = now_ms() - (cfg.pending_ttl_hours as i64) * 3_600_000;
                    {
                        let mut st = self.state.lock().unwrap();
                        let j = &mut st.jars[i];
                        j.last_ts = to;
                        j.backfilled = true;
                        while j.seen.len() > 2000 { j.seen.remove(0); }
                        j.pending.retain(|p| p.created_at >= ttl);
                        j.bit_orders.retain(|o| o.created_at >= ttl);
                    }
                    self.save();
                }
                Err(e) => {
                    let code = self.state.lock().unwrap().jars[i].code.clone();
                    log(&format!("statement poll failed [{}]: {}", code, e));
                    ok = false;
                }
            }
        }
        ok
    }
}

pub fn run_poller(ctx: Arc<Ctx>) {
    let mut last_jar = 0i64;
    loop {
        let token = !ctx.cfg().token.is_empty();
        let unresolved = ctx.state.lock().unwrap().jars.iter()
            .any(|j| j.statement_account.is_empty());
        let watching = now_ms() < *ctx.watch_until.lock().unwrap();
        // after a form submit, refresh jar title/balance/goal every 60 s until the
        // donation is fetched (stop_watch) or the 10-minute watch expires
        let jar_interval: i64 = if token && (unresolved || watching) { 60_000 }
            else { (ctx.cfg().idle_poll_seconds.max(60) * 1000) as i64 };
        if now_ms() - last_jar > jar_interval {
            if let Err(e) = ctx.refresh_jars() { log(&format!("client-info failed: {}", e)); }
            last_jar = now_ms();
        }

        let ok = ctx.poll_once();
        let cfg = ctx.cfg();

        // 20 s for the first 5 min after a donation is expected, then 60 s for 10 min, then quiet.
        let wait = if !ok {
            60_000
        } else {
            let now = now_ms();
            let wu = *ctx.watch_until.lock().unwrap();
            let ws = *ctx.watch_start.lock().unwrap();
            let secs = if now < wu {
                if now - ws < 5 * 60_000 { cfg.poll_seconds.clamp(15, 600) } else { 60 }
            } else if cfg.features.timer {
                // marathon mode: poll at the user-set interval (never the fast form-poll rate)
                cfg.timer.poll_seconds.clamp(15, 86_400)
            } else {
                cfg.idle_poll_seconds.clamp(60, 86_400)
            };
            secs * 1000
        };

        let guard = ctx.watch_until.lock().unwrap();
        let _ = ctx.cv.wait_timeout(guard, Duration::from_millis(wait)).unwrap();
    }
}
