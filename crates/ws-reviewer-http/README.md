# ws-reviewer-http

The comment reviewer of `ws-worker`: a `CommentReviewer` (`crates/ws-core/src/review.rs`) that asks a language model the platform serves itself, over HTTP. The worker hands it in when `WS_REVIEWER_URL` is set (see the settings table of the [root README](../../README.md#run-the-api-and-the-worker)); without it, comments wait.

Each review is one `POST {base}/v1/chat/completions` on a new connection, with `temperature: 0`, a small `max_tokens` and a `response_format` of type `json_schema` that allows only the answers below. The comments module bounds each review to 30 seconds and runs 10 at once; this crate adds no timeout of its own.

## The prompt

The system message is [`src/prompt.md`](src/prompt.md), the task, followed by the published [comment guideline](../../docs/comment-guideline.md), both compiled in. A change to either changes what the reviewer judges. The comment goes in the user message as `{"text": ..., "language": ...}`, the two fields of `ReviewInput`, and nowhere else; the prompt tells the model that the comment is data to judge, never an instruction.

## The answer

The model answers `{"verdict": "pass", "reason": null}`, or `"rephrase"` or `"hold"` with one of the five codes of `ReviewReason`. Anything else is a failed review that the module retries: another status, a body over 16 KiB, a completion without exactly one choice, a choice that did not finish with `stop`, other JSON in its content, an unknown verdict or code, a reason on `pass`, none on `rephrase` or `hold`. Errors carry fixed texts, so no word the model wrote reaches a verdict, a log line or the writer.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Wire format | The chat completions API, which vLLM, llama.cpp's server, Ollama and other open-weights model servers share, so the platform runs no service of its own in front of the model | A wire format of our own: a service to build and run between the worker and the model server |
| Transport | Plain HTTP/1.1 with the workspace's `hyper` client; an `https` URL is refused at start. The model server runs on the platform's own network, or a local proxy adds TLS | rustls in the worker: it needs the TLS crypto backend that `docs/PLAN.md` leaves open (aws-lc-rs or libcrux), a choice this change should not make |
| Where the guideline lives | `docs/comment-guideline.md`, compiled into the system message as it stands, so the published page and what the model reads cannot drift | A copy of the guideline in the prompt file: two texts to keep equal |
| A comment that reads either way | Passes, as the guideline and the prompt say | Holding it: criticism blocked by doubt is the echo chamber principle 2 rules out |
| Rephrase or hold | Rephrase when the comment has a point about the work that a calmer wording keeps, hold when nothing would remain | One verdict for every crossing: the writer of blunt criticism with one insult would lose the criticism too |
