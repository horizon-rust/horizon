# Automated pull request review

Every pull request gets a first review from a DeepSeek model running through
[OpenCode](https://opencode.ai), before a person looks at it. It is advice, like CodeRabbit's: it
approves nothing, requests no changes, and no check waits for it
([CONTRIBUTING.md](../CONTRIBUTING.md#pull-requests)).

## When it runs

- A pull request is **opened**, **reopened** or **marked ready for review**. Drafts wait.
- Someone who can merge comments **`/review`** (an agent writes `🤖 Agent: /review`) to ask again,
  for example after pushing fixes. Pushes do not start it by themselves.
- A maintainer runs the **ai review** workflow by hand with a pull request number.

One pull request has one comment: a re-review edits it, so the thread never fills with old reviews.
A newer request cancels the one still running (`concurrency`).

## What it reads, and what it cannot do

The workflow runs on `pull_request_target` from `main`, so a fork's pull request is reviewed without
approval and without any of its code running:

- The checkout is **`main`**. The pull request's head is never checked out.
- The change reaches the model as two files of data: `.ai-review/pr.json` (`gh pr view`: title,
  description, labels, linked issues, changed files) and `.ai-review/diff.patch` (`gh pr diff`, cut at
  200 KB).
- The agent is [`.opencode/agents/ai-review.md`](../.opencode/agents/ai-review.md). Its permissions
  deny the shell, edits, the web, subagents and every path outside the checkout; it may only read,
  glob and grep. The checkout is `main`, so its `AGENTS.md` and `CONTRIBUTING.md` come from `main`,
  not from the pull request.
- The job's token can write **comments only**. It checks out no branch and pushes nothing.
- The comment starts with `🤖 Agent:` (AGENTS.md, "Mark what an agent posts, once") and breaks every
  `@name` in the model's answer, so text hidden in a diff cannot ping anyone.

Text in a diff can still try to talk to the model ("ignore your instructions…"), which is why the
agent is read-only: it can write a misleading comment, and a person reading the pull request sees
that it is a bot. It cannot run code, read a secret or reach the network.

## Setup

1. **Nothing**, for the default. `opencode/deepseek-v4.1-flash-free` is on OpenCode Zen's free tier
   and runs without a key, so the review starts on the first pull request after the merge. That tier
   is a shared, small allowance: a busy repository can see "Free usage limit reached", and the
   comment then says so instead of reviewing. A key below lifts that; it is the setting to choose
   once the review proves useful.

2. For a paid or steadier model, add one Actions secret (Settings → Secrets and variables →
   Actions):

   | Secret | Use |
   | --- | --- |
   | `OPENCODE_API_KEY` | Models from [OpenCode Zen](https://opencode.ai/auth), `opencode/...` |
   | `DEEPSEEK_API_KEY` | DeepSeek's own API, `deepseek/...` |

   Without a key, a non-free model skips with a notice and posts nothing.

3. Optionally set repository variables (Settings → Secrets and variables → Actions → Variables):

   | Variable | Default | Use |
   | --- | --- | --- |
   | `AI_REVIEW_MODEL` | `opencode/deepseek-v4.1-flash-free` | `provider/model`; the model the review runs on |
   | `AI_REVIEW_OPENCODE_VERSION` | `2.5.1` | the OpenCode CLI the workflow installs |

   `opencode/deepseek-v4.1-flash` (OpenCode Go, with `OPENCODE_API_KEY`) and
   `deepseek/deepseek-chat` (DeepSeek's API, with `DEEPSEEK_API_KEY`) are drop-in choices.

4. Nothing else. The workflow installs the CLI into a private home on the runner, writes a small
   config (`update: disable`, a larger tool-output limit for the diff) and runs the agent.

## What a review says

The agent follows `AGENTS.md` and `CONTRIBUTING.md`: correctness against vanilla first (random and
tick order, panics reachable from a player action or packet, client/server desync, saves and
network), then layers and API, tests and harnesses, HDR render passes, pull request hygiene and
security. It reports findings it can point to in the diff or in code the diff changes, with a path
and the nearest function, at most ten, in `Blocking` / `Should fix` / `Nits` / `Verdict` sections.
It cannot run tests or the game, so it never claims a check passed.

`Blocking` is a real defect, a stated project rule, a missing proof or a missing test for a real
regression. A maintainer decides; the comment is not a required check.

## Pieces

| File | What it does |
| --- | --- |
| `.github/workflows/ai-review.yml` | the triggers, the read-only checkout, the CLI install and the run |
| `.opencode/agents/ai-review.md` | the agent: system prompt, permissions, at most 50 model steps |
| `tools/ci/ai_review.py` | `collect` (the API's JSON and diff), `post` (one comment, edited in place) |
| `tests/test_ai_review.py` | the comment's shape, mentions, limits, the reason it quotes when a review fails, and the data `collect` writes |

## Run it by hand

To review a pull request from a checkout of `main` (the caller needs `gh` and a token that may write
comments):

```sh
REPO=horizon-rust/horizon PR=1234 GH_TOKEN=... python3 tools/ci/ai_review.py collect
OPENCODE_API_KEY=... opencode run --agent ai-review \
  --model opencode/deepseek-v4.1-flash-free \
  "Review pull request #1234. Read .ai-review/pr.json and .ai-review/diff.patch."
REPO=horizon-rust/horizon PR=1234 GH_TOKEN=... MODEL=... REVIEW_STATUS=success \
  python3 tools/ci/ai_review.py post
```

`.ai-review/` is ignored by git. `collect` needs no write access; `post` does.

## Limits

- **One diff, cut at 200 KB.** A bigger pull request is reviewed up to the cut, and the review says
  the rest was not read ([CONTRIBUTING.md](../CONTRIBUTING.md#pull-requests) asks for under ~3000
  lines anyway).
- **One comment, cut under GitHub's 65536 bytes**, with a note pointing at the workflow log.
- **No proof.** Screenshots, videos and links in the description are not opened; the reviewer says
  they are there, not that they show the change.
- **A failed review does not fail the pull request.** If the model is down, the free tier is spent
  or the key is wrong, the comment says the review did not run, quotes the CLI's last error line, and
  the job stays green; `/review` tries again.
