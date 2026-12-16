// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use openskydive_core::{AgentRequest, AgentSession, SessionBinding, SessionState};

fn session(id: &str) -> AgentSession {
    AgentSession::new(SessionBinding {
        client_id: "test".into(),
        session_id: id.into(),
    })
}

fn submit(session: &mut AgentSession, prompt: &str) -> AgentRequest {
    session.submit(prompt, None).expect("prompt accepted").clone()
}

fn reply(text: &str) -> Arc<str> {
    text.into()
}

#[test]
fn blank_input_does_not_replace_running_request() {
    let mut session = session("A");
    let request = submit(&mut session, "  inspect the table\n");
    assert_eq!(&*request.text, "inspect the table");
    assert_eq!(&request.binding, session.binding());
    assert!(session.submit("\n \t ", None).is_none());
    assert_eq!(session.active_request(), Some(&request));
}

#[test]
fn replacing_a_prompt_discards_late_success_and_failure() {
    let mut session = session("A");
    let first = submit(&mut session, "all regions");
    let second = submit(&mut session, "east only");

    session.complete(first.id, reply("all"));
    session.fail(first.id);
    assert_eq!(session.active_request(), Some(&second));
    session.complete(second.id, reply("east"));
    assert_eq!(session.state(), &SessionState::Completed(reply("east")));
}

#[test]
fn stop_invalidates_replies_even_after_repeating_the_same_prompt() {
    let mut session = session("A");
    let old = submit(&mut session, "sort");
    session.stop();
    session.complete(old.id, reply("late"));
    assert_eq!(session.state(), &SessionState::Stopped);

    let current = submit(&mut session, "sort");
    session.fail(old.id);
    session.complete(old.id, reply("still late"));
    assert_eq!(session.active_request(), Some(&current));
    session.complete(current.id, reply("fresh"));
    assert_eq!(session.state(), &SessionState::Completed(reply("fresh")));
}

#[test]
fn reply_from_another_session_is_ignored() {
    let mut first = session("A");
    let mut second = session("B");
    let foreign = submit(&mut first, "hello");
    let local = submit(&mut second, "hello");
    second.complete(foreign.id, reply("from A"));
    assert_eq!(second.active_request(), Some(&local));
}

#[test]
fn terminal_result_is_accepted_only_once_and_can_be_retried() {
    let mut session = session("A");
    let request = submit(&mut session, "hello");
    session.fail(request.id);
    session.complete(request.id, reply("duplicate"));
    session.stop();
    assert_eq!(session.state(), &SessionState::Failed);

    let retry = submit(&mut session, "hello");
    session.complete(retry.id, reply("ok"));
    assert_eq!(session.state(), &SessionState::Completed(reply("ok")));
}
