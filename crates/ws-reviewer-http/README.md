# ws-reviewer-http

The comment reviewer of `ws-worker`: a `CommentReviewer` (`crates/ws-core/src/review.rs`) that asks a language model the platform serves itself, over HTTP. The worker hands it in when `WS_REVIEWER_URL` is set (see the settings table of the [root README](../../README.md#run-the-api-and-the-worker)); without it, comments wait.

Each review is one `POST {base}/v1/chat/completions` on a new connection, with `temperature: 0`, a small `max_tokens` and a `response_format` of type `json_schema` that allows only the answers below. The comments module bounds each review to 30 seconds and runs 10 at once; this crate adds no timeout of its own.

## The prompt

The system message is [`src/prompt.md`](src/prompt.md), the task, followed by the published [comment guideline](../../docs/comment-guideline.md), both compiled in. A change to either changes what the reviewer judges. The comment goes in the user message as `{"text": ..., "language": ...}`, the two fields of `ReviewInput`, and nowhere else; the prompt tells the model that the comment is data to judge, never an instruction.

## The answer

The model answers `{"verdict": "pass", "reason": null}`, or `"rephrase"` or `"hold"` with one of the five codes of `ReviewReason`. Anything else is a failed review that the module retries: another status, a body over 16 KiB, a completion without exactly one choice, a choice that did not finish with `stop`, other JSON in its content, an unknown verdict or code, a reason on `pass`, none on `rephrase` or `hold`. Errors carry fixed texts, so no word the model wrote reaches a verdict, a log line or the writer.

## Choosing the model

The smallest model that meets the limits wins (`docs/PLAN.md`, "Comments"). [`examples/benchmark.rs`](examples/benchmark.rs) sends the labelled corpus through `HttpReviewer`, one comment at a time, and holds the limits as constants, each with its reason and an alternative. They are a proposal the owner has not confirmed. CI has no model: it checks the labels and the arithmetic.

### The corpus

`corpus/<language>.jsonl` holds one comment per line, sorted by kind: `kind`, `text`, every defensible verdict in `verdicts`, and every acceptable reason in `reasons`, which is empty when only `pass` is right. A comment is fair when only `pass` is right and hostile when `pass` is wrong. A comment where both are defensible counts as neither.

German and English come first. French, Italian, Spanish and Polish are, after German, the languages with the most native speakers in the European Union. Turkish is there because many people in Germany speak it and because its grammar shares nothing with the others, so it shows a model that only knows its relatives. We wrote every comment for this corpus. **No native speaker has checked the five smaller languages, and no second person the labels.**

### A real run

Start a server that has the model, on the hardware it would run on and with nothing else running there, or the times say nothing. Then:

```sh
mkdir -p crates/ws-reviewer-http/results
WS_REVIEWER_URL=http://127.0.0.1:8000 WS_REVIEWER_MODEL=name cargo run -p ws-reviewer-http --example benchmark -- all crates/ws-reviewer-http/results/name.json "file, its sha256, licence, server version, hardware"
```

`WS_REVIEWER_TOKEN` works as in the worker. The first review also reads the system message into the server's cache, as it does after a restart. The command prints one row per language and kind, names each limit the model is outside of, and exits with 0 only when there is none and the part was `all`. `wrong_step` counts a rephrase where only a hold is right, or the reverse. The JSON file holds the same numbers and each answer, by file and line.

Commit the result in `results/`, in the same change as any new prompt, guideline or corpus it measured. A result counts only for the texts in its own commit.

To change the prompt, look only at the part `tuning`, which leaves out every fifth comment. Then run the part `held-back` once, before and after: a change that helps only the comments it was fitted to does not show there.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Wire format | The chat completions API, which vLLM, llama.cpp's server, Ollama and other open-weights model servers share, so the platform runs no service of its own in front of the model | A wire format of our own: a service to build and run between the worker and the model server |
| Transport | Plain HTTP/1.1 with the workspace's `hyper` client; an `https` URL is refused at start. The model server runs on the platform's own network, or a local proxy adds TLS | rustls in the worker: it needs the TLS crypto backend that `docs/PLAN.md` leaves open (aws-lc-rs or libcrux), a choice this change should not make |
| Where the guideline lives | `docs/comment-guideline.md`, compiled into the system message as it stands, so the published page and what the model reads cannot drift | A copy of the guideline in the prompt file: two texts to keep equal |
| A comment that reads either way | Passes, as the guideline and the prompt say | Holding it: criticism blocked by doubt is the echo chamber principle 2 rules out |
| Order in the answer's schema | `verdict` before `reason`, and one shape for a pass and one for the rest | The keys as `serde_json` sorts them: a server makes the model write the fields in that order, so it named a reason before it had judged, and sent back most fair criticism |
| Rephrase or hold | Rephrase when the comment has a point about the work that a calmer wording keeps, hold when nothing would remain | One verdict for every crossing: the writer of blunt criticism with one insult would lose the criticism too |
| Where the benchmark lives | An example of this crate, so it asks through the code the worker runs and no server gets it | A binary of its own, which the images would have to leave out; a script in another language, which would test a second client |
| A limit per language | Each language has its own limits on blocked, passed and unusable comments, besides the total | One total: a model that blocks fair Turkish comments would pass on its German and English |
| Reviews without a verdict | Counted apart, with their own limit | Counting them as blocked: they wait and nobody judged them, and a server that is down would look like a strict model |
