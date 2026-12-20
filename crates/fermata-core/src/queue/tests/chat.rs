//! Chat replay jobs, which run apart from saves.

use super::*;

#[test]
fn a_saved_broadcast_queues_its_chat_in_the_context_its_media_ended_in() {
    let queue = Queue::new();
    let saved = Job {
        origin: Origin::Rule(RuleId(3)),
        ..media(item(20))
    };
    let workspace = &mut lock(&queue.workspace);
    let chat = after_media(workspace, &saved, Context::SignedIn, queue.now).unwrap();
    assert_eq!(
        (chat.purpose, chat.state, chat.origin, chat.context, chat.at),
        (
            Purpose::Chat,
            State::Waiting,
            Origin::Rule(RuleId(3)),
            Context::SignedIn,
            Some(queue.now)
        )
    );
    // An open chat job stays as it is.
    let again = after_media(workspace, &saved, Context::Anonymous, queue.now).unwrap();
    assert_eq!(again, chat);
    // An ended one starts a new round.
    let mut ended = again;
    ended.state = State::Ended;
    workspace.put_job(&mut ended).unwrap();
    let next = after_media(workspace, &saved, Context::Anonymous, queue.now).unwrap();
    assert_eq!(
        (next.id, next.round, next.state, next.context),
        (chat.id, 2, State::Waiting, Context::Anonymous)
    );
}

impl Queue {
    /// Runs the job that the save runner, or with `chat` the chat runner of that context, takes
    /// now, and returns it with what comes next.
    fn take(&self, chat: Option<Context>) -> (Option<(ItemId, Purpose, Context)>, Next) {
        let mut taken = None;
        let work = |job: &Job| {
            taken = Some((job.item, job.purpose, job.context));
            Some((Outcome::Done, job.context))
        };
        let (workspace, anonymous, signed_in) = (&self.workspace, &self.anonymous, &self.signed_in);
        let next = match chat {
            None => run_next(
                workspace,
                anonymous,
                signed_in,
                &self.account,
                &[],
                || self.now,
                work,
            ),
            Some(context) => run_chat(
                workspace,
                anonymous,
                signed_in,
                &self.account,
                context,
                || self.now,
                work,
            ),
        };
        (taken, next.unwrap())
    }
}

#[test]
fn chat_runs_apart_from_saves_in_the_runner_of_its_context() {
    let queue = Queue::new();
    {
        let workspace = &mut lock(&queue.workspace);
        enqueue(
            workspace,
            item(22),
            Purpose::Media,
            Quality::Best,
            Origin::User,
            queue.now,
        )
        .unwrap();
        after_media(workspace, &media(item(21)), Context::Anonymous, queue.now).unwrap();
        after_media(workspace, &media(item(23)), Context::SignedIn, queue.now).unwrap();
    }
    // The save runner takes the save and never a chat job.
    assert_eq!(
        queue.take(None).0,
        Some((item(22), Purpose::Media, Context::Anonymous))
    );
    assert_eq!(queue.take(None), (None, Next::Idle));
    // With someone signed in, each context's runner takes its own chat job.
    queue.account.sign_in_again();
    assert_eq!(
        queue.take(Some(Context::SignedIn)).0,
        Some((item(23), Purpose::Chat, Context::SignedIn))
    );
    assert_eq!(queue.take(Some(Context::SignedIn)), (None, Next::Idle));
    assert_eq!(
        queue.take(Some(Context::Anonymous)).0,
        Some((item(21), Purpose::Chat, Context::Anonymous))
    );
}

#[test]
fn a_chat_that_would_start_signed_in_runs_signed_out_while_no_one_is_signed_in() {
    let queue = Queue::new();
    after_media(
        &mut lock(&queue.workspace),
        &media(item(24)),
        Context::SignedIn,
        queue.now,
    )
    .unwrap();
    assert_eq!(queue.take(Some(Context::SignedIn)), (None, Next::Idle));
    assert_eq!(
        queue.take(Some(Context::Anonymous)).0,
        Some((item(24), Purpose::Chat, Context::Anonymous))
    );
}

#[test]
fn saves_and_promotions_run_while_a_chat_replay_runs() {
    let queue = Queue::new();
    {
        let workspace = &mut lock(&queue.workspace);
        after_media(workspace, &media(item(25)), Context::Anonymous, queue.now).unwrap();
        enqueue(
            workspace,
            item(26),
            Purpose::Media,
            Quality::Best,
            Origin::User,
            queue.now,
        )
        .unwrap();
        hand_off(workspace, item(25), Origin::User, queue.now).unwrap();
    }
    let mut beside = Vec::new();
    let (chat, _) = {
        let mut taken = None;
        let next = run_chat(
            &queue.workspace,
            &queue.anonymous,
            &queue.signed_in,
            &queue.account,
            Context::Anonymous,
            || queue.now,
            |job| {
                taken = Some((job.item, job.purpose, job.context));
                // While the replay runs, the save runner takes the other item's save, then this
                // item's promotion, in the order they were queued.
                beside.push(queue.take(None).0);
                beside.push(queue.take(None).0);
                beside.push(queue.take(None).0);
                Some((Outcome::Done, job.context))
            },
        )
        .unwrap();
        (taken, next)
    };
    assert_eq!(chat, Some((item(25), Purpose::Chat, Context::Anonymous)));
    assert_eq!(
        beside,
        [
            Some((item(26), Purpose::Media, Context::Anonymous)),
            Some((item(25), Purpose::Promote, Context::Anonymous)),
            None,
        ]
    );
}
