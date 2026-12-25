//! Every app lives in its own folder here and is switched on in `client.toml`.
//! This file is the only place that connects them to the rest of the program.

pub mod archive;
pub mod browse;
pub mod cad;
pub mod cams;
pub mod changes;
pub mod charts;
pub mod chats;
pub mod crm;
pub mod fleet;
pub mod flows;
pub mod gateway;
pub mod inbox;
pub mod invoices;
pub mod links;
pub mod mytime;
pub mod news;
pub mod phone;
pub mod pictures;
pub mod posts;
pub mod seo;
pub mod topics;
pub mod study;
pub mod convert;
pub mod slides;
pub mod team;
pub mod bots;
pub mod signing;
pub mod speech;
pub mod staff;
pub mod stock;
pub mod surveys;
pub mod uptime;
pub mod video;
pub mod webtext;

use crate::auth::{Role, User};
use crate::config::Config;
use crate::db::Writer;
use crate::error::{AppError, Result};
use crate::{alerts, clients, App};
use axum::Router;
use maud::{html, Markup};

/// What the apps keep in memory while the program runs.
pub struct Running {
    pub uptime: uptime::Engine,
    pub changes: changes::Engine,
    pub links: links::Engine,
    pub news: news::Engine,
    pub signing: signing::Engine,
    pub inbox: inbox::Engine,
    pub archive: archive::Engine,
    pub posts: posts::Engine,
    pub charts: charts::Engine,
    pub fleet: fleet::Engine,
    pub mytime: mytime::Engine,
    pub flows: flows::Engine,
    pub webtext: webtext::Engine,
    pub browse: browse::Engine,
    pub gateway: gateway::Engine,
    pub seo: seo::Engine,
    pub topics: topics::Engine,
    pub study: study::Engine,
    pub convert: convert::Engine,
    pub slides: slides::Engine,
    pub team: team::Engine,
    pub phone: phone::Engine,
    pub speech: speech::Engine,
    pub video: video::Engine,
    pub cad: cad::Engine,
    pub cams: cams::Engine,
    pub pictures: pictures::Engine,
    pub bots: bots::Engine,
}

impl Running {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        Ok(Self {
            uptime: uptime::engine(),
            changes: changes::Engine::new(config)?,
            links: links::Engine::default(),
            news: news::Engine::new(config)?,
            signing: signing::Engine::new(config)?,
            inbox: inbox::Engine::new(config)?,
            archive: archive::Engine::default(),
            posts: posts::Engine::new()?,
            charts: charts::Engine::new()?,
            fleet: fleet::Engine::new(config)?,
            mytime: mytime::Engine::default(),
            flows: flows::Engine::new(config)?,
            webtext: webtext::Engine::new(config)?,
            browse: browse::Engine::new(config),
            gateway: gateway::Engine::new(config)?,
            seo: seo::Engine::new(config)?,
            topics: topics::Engine::new(config)?,
            study: study::Engine::new(config)?,
            convert: convert::Engine::new(config),
            slides: slides::Engine::new(config),
            team: team::Engine::new(config)?,
            phone: phone::Engine::new(config),
            speech: speech::Engine::default(),
            video: video::Engine::new(config),
            cad: cad::Engine::new(config),
            cams: cams::Engine::default(),
            pictures: pictures::Engine::default(),
            bots: bots::Engine::new(config)?,
        })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    uptime::create_tables(w)?;
    changes::create_tables(w)?;
    links::create_tables(w)?;
    news::create_tables(w)?;
    surveys::create_tables(w)?;
    chats::create_tables(w)?;
    signing::create_tables(w)?;
    inbox::create_tables(w)?;
    staff::create_tables(w)?;
    stock::create_tables(w)?;
    archive::create_tables(w)?;
    posts::create_tables(w)?;
    charts::create_tables(w)?;
    fleet::create_tables(w)?;
    mytime::create_tables(w)?;
    flows::create_tables(w)?;
    webtext::create_tables(w)?;
    browse::create_tables(w)?;
    gateway::create_tables(w)?;
    seo::create_tables(w)?;
    topics::create_tables(w)?;
    study::create_tables(w)?;
    convert::create_tables(w)?;
    slides::create_tables(w)?;
    team::create_tables(w)?;
    phone::create_tables(w)?;
    speech::create_tables(w)?;
    video::create_tables(w)?;
    cad::create_tables(w)?;
    cams::create_tables(w)?;
    pictures::create_tables(w)?;
    bots::create_tables(w)?;
    Ok(())
}

pub fn routes(config: &Config) -> Router<App> {
    let mut router = Router::new();
    if config.apps.uptime {
        router = router.merge(uptime::routes(config));
    }
    if config.apps.changes {
        router = router.merge(changes::routes());
    }
    if config.apps.links {
        router = router.merge(links::routes());
    }
    if config.apps.news {
        router = router.merge(news::routes());
    }
    if config.apps.surveys {
        router = router.merge(surveys::routes());
    }
    if config.apps.chats {
        router = router.merge(chats::routes());
    }
    if config.apps.signing {
        router = router.merge(signing::routes());
    }
    if config.apps.inbox {
        router = router.merge(inbox::routes());
    }
    if config.apps.staff {
        router = router.merge(staff::routes());
    }
    if config.apps.stock {
        router = router.merge(stock::routes());
    }
    if config.apps.archive {
        router = router.merge(archive::routes());
    }
    if config.apps.posts {
        router = router.merge(posts::routes());
    }
    if config.apps.charts {
        router = router.merge(charts::routes());
    }
    if config.apps.fleet {
        router = router.merge(fleet::routes());
    }
    if config.apps.mytime {
        router = router.merge(mytime::routes());
    }
    if config.apps.flows {
        router = router.merge(flows::routes());
    }
    if config.apps.webtext {
        router = router.merge(webtext::routes());
    }
    if config.apps.browse {
        router = router.merge(browse::routes());
    }
    if config.apps.gateway {
        router = router.merge(gateway::routes());
    }
    if config.apps.seo {
        router = router.merge(seo::routes());
    }
    if config.apps.topics {
        router = router.merge(topics::routes());
    }
    if config.apps.study {
        router = router.merge(study::routes());
    }
    if config.apps.convert {
        router = router.merge(convert::routes());
    }
    if config.apps.slides {
        router = router.merge(slides::routes());
    }
    if config.apps.team {
        router = router.merge(team::routes());
    }
    if config.apps.speech {
        router = router.merge(speech::routes(&config.speech));
    }
    if config.apps.cams {
        router = router.merge(cams::routes());
    }
    if config.apps.pictures {
        router = router.merge(pictures::routes(&config.pictures));
    }
    if config.apps.cad {
        router = router.merge(cad::routes());
    }
    if config.apps.video {
        router = router.merge(video::routes(&config.video));
    }
    if config.apps.phone {
        router = router.merge(phone::routes());
    }
    if config.apps.bots {
        router = router.merge(bots::routes());
    }
    if config.apps.crm {
        router = router.merge(crm::routes());
    }
    if config.apps.use_clients() {
        router = router.merge(clients::routes());
    }
    if config.apps.invoices {
        router = router.merge(invoices::routes());
    }
    if config.apps.use_alerts() {
        router = router.merge(alerts::routes());
    }
    router
}

/// Menu entries of the enabled apps: address, label and the role that sees it.
/// The first one a person may see is their start page.
pub fn menu(config: &Config) -> Vec<(&'static str, &'static str, Role)> {
    let mut menu = Vec::new();
    if config.apps.uptime {
        menu.extend(uptime::MENU);
    }
    if config.apps.changes {
        menu.extend(changes::MENU);
    }
    if config.apps.links {
        menu.push(links::MENU);
    }
    if config.apps.news {
        menu.extend(news::MENU);
    }
    if config.apps.surveys {
        menu.push(surveys::MENU);
    }
    if config.apps.chats {
        menu.push(chats::MENU);
    }
    if config.apps.signing {
        menu.push(signing::MENU);
    }
    if config.apps.inbox {
        menu.push(inbox::MENU);
    }
    if config.apps.staff {
        menu.extend(staff::MENU);
    }
    if config.apps.stock {
        menu.extend(stock::MENU);
    }
    if config.apps.archive {
        menu.push(archive::MENU);
    }
    if config.apps.posts {
        menu.push(posts::MENU);
    }
    if config.apps.charts {
        menu.push(charts::MENU);
    }
    if config.apps.fleet {
        menu.extend(fleet::MENU);
    }
    if config.apps.mytime {
        menu.extend(mytime::MENU);
    }
    if config.apps.flows {
        menu.extend(flows::MENU);
    }
    if config.apps.webtext {
        menu.extend(webtext::MENU);
    }
    if config.apps.browse {
        menu.push(browse::MENU);
    }
    if config.apps.gateway {
        menu.extend(gateway::MENU);
    }
    if config.apps.seo {
        menu.push(seo::MENU);
    }
    if config.apps.topics {
        menu.push(topics::MENU);
    }
    if config.apps.study {
        menu.push(study::MENU);
    }
    if config.apps.convert {
        menu.extend(convert::MENU);
    }
    if config.apps.slides {
        menu.extend(slides::MENU);
    }
    if config.apps.team {
        menu.push(team::MENU);
    }
    if config.apps.speech {
        menu.extend(speech::MENU);
    }
    if config.apps.cams {
        menu.extend(cams::MENU);
    }
    if config.apps.pictures {
        menu.extend(pictures::MENU);
    }
    if config.apps.cad {
        menu.extend(cad::MENU);
    }
    if config.apps.video {
        menu.extend(video::MENU);
    }
    if config.apps.phone {
        menu.push(phone::MENU);
    }
    if config.apps.bots {
        menu.push(bots::MENU);
    }
    if config.apps.crm {
        menu.extend(crm::MENU);
    }
    if config.apps.use_clients() {
        menu.push(clients::MENU);
    }
    if config.apps.invoices {
        menu.push(invoices::MENU);
    }
    if config.apps.use_alerts() {
        menu.push(alerts::MENU);
    }
    menu
}

pub fn start_jobs(app: &App) {
    if app.config.apps.bots {
        tokio::spawn(bots::run_learner(app.clone()));
    }
    if app.config.apps.convert {
        tokio::spawn(convert::run_reader(app.clone()));
    }
    if app.config.apps.slides {
        if let Err(e) = slides::after_restart(app) { eprintln!("presentations: {}", e.message); }
    }
    if app.config.apps.speech {
        tokio::spawn(speech::run_work(app.clone()));
    }
    if app.config.apps.cams {
        if let Err(e) = cams::after_restart(app) { eprintln!("cameras: {}", e.message); }
        tokio::spawn(cams::run_cameras(app.clone()));
    }
    if app.config.apps.pictures {
        tokio::spawn(pictures::run(app.clone()));
    }
    if app.config.apps.cad {
        if let Err(e) = cad::after_restart(app) { eprintln!("parts: {}", e.message); }
    }
    if app.config.apps.video {
        if let Err(e) = video::after_restart(app) { eprintln!("videos: {}", e.message); }
        tokio::spawn(video::run_films(app.clone()));
        tokio::spawn(video::run_longs(app.clone()));
    }
    if app.config.apps.phone {
        if let Err(e) = phone::after_restart(app) { eprintln!("phone calls: {}", e.message); }
    }
    if app.config.apps.team {
        tokio::spawn(team::run_routines(app.clone()));
    }
    if app.config.apps.study {
        tokio::spawn(study::run_reader(app.clone()));
    }
    if app.config.apps.topics {
        tokio::spawn(topics::run_looks(app.clone()));
    }
    if app.config.apps.seo {
        tokio::spawn(seo::run_checks(app.clone()));
    }
    if app.config.apps.uptime {
        tokio::spawn(uptime::run_scheduler(app.clone()));
    }
    if app.config.apps.changes {
        tokio::spawn(changes::run_scheduler(app.clone()));
    }
    if app.config.apps.links {
        tokio::spawn(links::save_clicks(app.clone()));
    }
    if app.config.apps.news {
        tokio::spawn(news::send_letters(app.clone()));
    }
    if app.config.apps.signing {
        tokio::spawn(signing::send_mails(app.clone()));
    }
    if app.config.apps.inbox {
        tokio::spawn(inbox::send_mails(app.clone()));
    }
    if app.config.apps.archive {
        tokio::spawn(archive::read_new(app.clone()));
    }
    if app.config.apps.posts {
        tokio::spawn(posts::publish_posts(app.clone()));
    }
    if app.config.apps.charts {
        tokio::spawn(charts::read_links(app.clone()));
    }
    if app.config.apps.fleet {
        fleet::start(app);
    }
    if app.config.apps.mytime {
        tokio::spawn(mytime::record(app.clone()));
    }
    if app.config.apps.flows {
        tokio::spawn(flows::run_flows(app.clone()));
    }
    if app.config.apps.webtext {
        tokio::spawn(webtext::run_reader(app.clone()));
    }
    if app.config.apps.browse {
        tokio::spawn(browse::run_helper(app.clone()));
    }
}

/// Runs once, when the program is stopped.
pub fn finish(app: &App) -> Result<()> {
    links::save_now(app)?;
    mytime::save_now(app)?;
    cams::save_now(app);
    Ok(())
}

/// Ends what would otherwise go on for as long as somebody looks at it.
pub fn stop(app: &App) {
    cams::stop(app);
}

/// Runs every hour.
pub fn tidy(app: &App) -> Result<()> {
    uptime::remove_old_checks(app)?;
    news::forget_unconfirmed(app)?;
    chats::forget_unfinished(app)?;
    bots::forget_old(app)?;
    fleet::forget_old(app)?;
    mytime::forget_old(app)?;
    flows::forget_old(app)?;
    browse::forget_old(app)?;
    gateway::forget_old(app)?;
    convert::forget_old(app)?;
    team::forget_old(app)?;
    phone::forget_old(app)?;
    speech::forget_old(app)?;
    video::forget_old(app)?;
    cams::forget_old(app)?;
    pictures::forget_old(app)?;
    Ok(())
}

/// The news that can start an automation, with words that follow "When".
pub fn events(config: &Config) -> Vec<(&'static str, &'static str)> {
    let mut events = Vec::new();
    if config.apps.uptime {
        events.extend([("down", "a website goes down"), ("up", "a website is back")]);
    }
    if config.apps.cams {
        events.extend([("sighting", "a camera sees somebody"), ("camera", "a camera has no picture, or is back")]);
    }
    if config.apps.changes {
        events.push(("changed", "a tracked page changes"));
    }
    if config.apps.chats {
        events.push(("chat_finished", "someone finishes a chat form"));
    }
    if config.apps.signing {
        events.extend([("document_signed", "everyone has signed a document"), ("document_declined", "someone declines to sign")]);
    }
    if config.apps.inbox {
        events.push(("new_message", "a visitor writes in the website chat"));
    }
    if config.apps.staff {
        events.push(("leave_requested", "someone asks for leave"));
    }
    if config.apps.stock {
        events.push(("stock_low", "an item runs low"));
    }
    if config.apps.posts {
        events.extend([("post_waiting", "a social post waits for approval"), ("post_failed", "a social post fails")]);
    }
    if config.apps.bots {
        events.push(("message_left", "someone leaves a message with an assistant"));
        events.push(("assistant_stopped", "an assistant has used its money for the month"));
    }
    if config.apps.topics {
        events.push(("topic_found", "something new is found for a topic"));
    }
    if config.apps.seo {
        events.push(("website_worse", "a website gets a worse score"));
    }
    if config.apps.gateway {
        events.push(("key_used_up", "a key has used up its money"));
    }
    if config.apps.browse {
        events.extend([("helper_asks", "the browser helper needs an answer"), ("helper_finished", "the browser helper finishes a task")]);
    }
    if config.apps.team {
        events.extend([("team_asks", "someone of the AI team needs an answer"), ("routine_done", "a routine of the AI team is done")]);
    }
    if config.apps.speech {
        events.push(("recording_written", "a recording is written down"));
    }
    if config.apps.pictures {
        events.push(("pictures_ready", "a set of pictures is ready"));
    }
    if config.apps.video {
        events.push(("video_ready", "a video is ready"));
    }
    if config.apps.phone {
        events.push(("phone_request", "the phone assistant notes a request"));
    }
    if config.apps.fleet {
        events.push(("vehicle", "a vehicle arrives, leaves or drives too fast"));
    }
    events
}

/// Passes news on to the automations. News must never fail because of them.
pub fn heard(app: &App, event: &str, text: &str) {
    if let Err(e) = flows::heard(app, event, text) {
        eprintln!("starting an automation failed: {}", e.message);
    }
}

/// What the enabled apps know about a client, for the client page.
pub fn client_sections(app: &App, user: &User, client: u64) -> Result<Markup> {
    let mut sections = Vec::new();
    if app.config.apps.crm {
        sections.push(crm::client_records(app, client)?);
    }
    if app.config.apps.invoices {
        sections.push(invoices::client_section(app, client)?);
    }
    if app.config.apps.crm {
        sections.push(crm::client_activity(app, user, client)?);
    }
    Ok(html! { @for section in sections { (section) } })
}

/// Called before a client is deleted. Refuses if an app still needs the client,
/// even one that is switched off, because its records are kept.
pub fn release_client(w: &Writer, client: u64) -> Result<()> {
    if invoices::has_client(w, client)? {
        return Err(AppError::conflict("This client has invoices, so it can't be deleted"));
    }
    if crm::has_client(w, client)? {
        return Err(AppError::conflict("This client has deals. Delete them first"));
    }
    crm::forget_client(w, client)?;
    Ok(())
}
