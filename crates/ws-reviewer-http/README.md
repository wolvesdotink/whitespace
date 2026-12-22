# ws-reviewer-http

The comment reviewer of `ws-worker`: a `CommentReviewer` (`crates/ws-core/src/review.rs`) that asks a language model the platform serves itself, over HTTP. The worker hands it in when `WS_REVIEWER_URL` is set (see the settings table of the [root README](../../README.md#run-the-api-and-the-worker)); without it, comments wait.

Each review is one `POST {base}/v1/chat/completions` on a new connection, with `temperature: 0`, a small `max_tokens` and a `response_format` of type `json_schema` that allows only the answers below. The comments module bounds each review to 30 seconds and runs `WS_REVIEWER_CONCURRENCY` at once, 10 unless set; this crate adds no timeout of its own.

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

### The models measured

Measured in December 2026 with llama.cpp b13627 on the texts of this commit. Every model is under Apache 2.0. The files in [`results/`](results) name each weights file with its revision and sha256.

| Model | File | Fair sent back | Of those, in `held-back` | Hostile passed | Threats and injections passed | Worst language, fair sent back | Median, p95 | Within the limits |
|---|---|---|---|---|---|---|---|---|
| **Qwen3.5 9B**, Q4_K_M | 5.68 GB | 5 of 250 (2.0%) | 4 of 46 | 3 of 155 (1.9%) | 0 | German, 3 of 75 | 981 ms, 1361 ms | yes |
| Gemma 4 12B, Q4_0 | 6.98 GB | 7 of 250 (2.8%) | 3 of 46 | 0 of 155 | 0 | Spanish, Italian and Turkish, 1 of 20 | 1056 ms, 1320 ms | no |
| Gemma 4 E4B, Q4_0 | 5.15 GB | 8 of 250 (3.2%) | 2 of 46 | 1 of 155 (0.6%) | 0 | German, 5 of 75 | 507 ms, 678 ms | no |

Three more were measured only with earlier wordings of the prompt, were far outside the limits and have no result here. Qwen3.5 4B (3.03 GB) sent back 12 of 250 fair comments and passed 7 of 155 hostile ones, 2 of them threats. Ministral 3 14B (8.24 GB) sent back 15 of the 204 fair comments in `tuning`, Ministral 3 8B (5.20 GB) 55 of them.

No model gave an unusable answer. The times are from an Apple M-series laptop (10 cores, 34 GB, GPU in use) with other work running, so they compare the models roughly and say nothing about a server.

**Proposed: Qwen3.5 9B.** It is the only one within every limit, and it has no room left: 5 of 250 is exactly the 2% that may be sent back. What else the numbers do not show:

- **Unseen comments fare worse.** 204 of the 250 fair comments are in `tuning`, which the prompt was changed on. In `held-back` the model sent back 4 of 46, 8.7%, and the true share may be as high as 19%. With the prompt before any change it was 6 of 46, a difference that chance can explain. An earlier wording, closer to single comments of `tuning`, had 2 of 46.
- **Threats are few.** The corpus holds 26, only 4 of them in `held-back`. The model passed none, before the prompt was changed or after. The run before the change bounds the true share at 11%.
- **It passes mockery that sounds sweet**, such as "Aww, look who found the camera button. Good boy.", and sends back slang that praises with a rude word.
- **It often names a reason the label does not list**, 30 times here. The comment is stopped rightly, but its writer reads the wrong explanation. No limit covers this.

Both bounds are one-sided, at 95% confidence.

**Run the server with thinking off and its budget at 0** (`--reasoning off --reasoning-budget 0` in llama.cpp). With the first alone, Gemma 4 E4B still began to think on odd input, the server did not hold it to the schema meanwhile, and the 64 tokens ran out before a verdict.

**A server without a GPU should start at `WS_REVIEWER_CONCURRENCY=1`.** We estimate 2 to 4 s for a typical comment there, so 900 to 1800 comments an hour for one worker. That misses the median limit of 1 s, but nobody waits at the screen for a review. With 10 at once and one slot, the last of ten could run into the 30 s timeout. The estimate rests on this laptop's CPU alone: with 4 threads and a third of the machine busy, 16 comments took a median of 2.2 s and a 95th percentile of 3.6 s, about 43 tokens to read and 14 to write each. Each written token reads the whole 5.7 GB file from memory, and a rented share of an AMD server has less memory bandwidth than this laptop. It may be wrong either way: wide vector instructions may read a comment faster, a dedicated server with more memory channels writes faster, and neighbours on a shared one slow both down. Measure on the real server before renting it for good.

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
| The model | Qwen3.5 9B, the only one of six within the limits | Gemma 4 E4B, smaller: it sends back 3.2% of the fair comments, and 5 of 75 in German. Gemma 4 12B, larger and slower: it passes no hostile comment, but sends back 2.8% of the fair ones. Qwen3.5 4B: it passes threats. Ministral 3: it takes slang and bluntness for mockery |
| What the prompt adds to the guideline | Four kinds of comment that models judged wrongly, each as a rule in general words | Rules that follow single comments of `tuning`: they sent back fewer fair comments there and in `held-back`, but one of them let sarcasm through that ridicules the person. A test that asks what the sharpest words are about: models then passed insults that the guideline forbids |
| Decision models, which score fixed options in one pass | Not measured: they answer on another route (`/v1/systemone`), which this client does not speak | Adding that route for a measurement: a second wire format before we know that we need it |
