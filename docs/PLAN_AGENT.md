# Plan: an agent inside the tool

2026-12-11. Asked for by Ronan: "add support for in tool agent support, currently I personally use lm studio
and openrouter but it should support whatever is available. With openrouter some of the image gen models can
be used as well, it should be able to be talked to about what user wants and understand how to use tool to
get result or edits."

Nothing here is built. This is the plan and the questions that need his answer first (section 9).

**Ruled 2026-12-11 (Ronan):** "No spending, your user would be using their own account or something like
open router that already charges them." So the tool has no spending cap, no cost display and no "this costs
money" question. The person's own account pays and the provider is where they watch it.

## 1. What it is

A chat panel in the app. You say what you want ("a town guard with a round shield, 8 directions", "the
back view shows the buckle, fix it", "make the tabard red"). The agent works the tool for you: it makes the
job, writes the description, queues the stages, reads the reports, re-rolls what failed its own checks,
edits pixels, and stops where a person has to decide.

It is a user of the tool, not a new way to make pictures. Everything it does goes through the same queue,
the same job files and the same undo history a person uses, and shows up in the same screens.

**What it never does** (these are not tools it has, so no prompt can talk it into them):

- Approve an anchor, facings, a view or a motion. It says "ready for you" and shows the picture.
- Delete or archive jobs, takes or files.
- Push, publish, install nodes or models, start or stop ComfyUI.
- Start GPU work without the gate in section 5.

## 2. Where it lives

In the Rust app (studio v2), as a new crate `rust/crates/sw-agent` and a panel in `rust/app`. Not in the
Python web app: the direction since 2026-12-07 is the Rust rewrite, and building it twice is waste.

Three parts:

| Part | What it does |
|---|---|
| **Provider** | Talks to a model server. One client for the OpenAI-style chat API with tools and streaming, which LM Studio, OpenRouter, Ollama and most others speak. |
| **Tools** | One list of things the agent can do, each with a name, a description, a JSON schema, a risk class and the Rust function behind it. |
| **Loop** | Sends the conversation and the tool list, runs the tool calls the model asks for (through the gate), feeds the results back, until the model answers in words or hits a limit. |

The tool list is written once. Later the same list is what the Rust app serves over MCP, so the app, the
in-app agent and outside agents stay in step (the project rule) without three copies.

## 3. Providers: "whatever is available"

One kind of connection covers nearly everything: a base address, an optional key, a model name.

| Preset | Address | Key | Leaves the machine |
|---|---|---|---|
| LM Studio | `http://localhost:1234/v1` | none | no |
| Ollama | `http://localhost:11434/v1` | none | no |
| OpenRouter | `https://openrouter.ai/api/v1` | yes | **yes** |
| Custom | any OpenAI-style address | optional | depends |

- **Finding what is there.** On the Settings screen the app probes the local ports and lists what answers.
  LM Studio's own list (`GET /api/v1/models`) says for each model whether it is loaded, its context length,
  and `capabilities.vision` and `capabilities.trained_for_tool_use`. OpenRouter's list can be filtered
  (`/api/v1/models?supported_parameters=tools`, `input_modalities=image`). The model picker shows three
  badges from those facts: tools, sees pictures, context size.
- **A model without tool support** can still chat (advice, prompt wording) but gets no tools; the panel says
  so instead of failing oddly.
- **Other vendors' own APIs** (Anthropic, Google, OpenAI direct) are not built separately at first: all are
  reachable through OpenRouter or an OpenAI-style address. Added only if that turns out not to be enough.
- **Measured 2026-12-11 on this machine:** LM Studio and Ollama were not running, so nothing was probed;
  no OpenRouter key is set in the environment. The API facts above are from the vendors' docs read that
  day. Not confirmed there and to be checked by a real call in step 1: OpenRouter's exact tool-call JSON on
  chat completions, and picture input to LM Studio as an `image_url` data address.

## 4. What the agent can do (the tools)

Small on purpose. A local model with 60 tool descriptions in its context does worse than one with 12; the
Python MCP server's 60 tools are the reference for what exists, not the list to hand over.

| Tool | Risk | What it is |
|---|---|---|
| `list_jobs`, `job` | read | The library and one job as the Job screen sees it (stages, facings, reports, warnings). |
| `next_step` | read | What the guide says this job needs now. The agent's compass: the rules already live there. |
| `queue` | read | What is waiting, running, failed, and why. |
| `help` | read | A page of the wiki (workflows, prompting lessons) when it needs to know how something works. |
| `look` | read* | One picture of a job, scaled down, for a model that sees. (*sends the picture to the provider.) |
| `new_job` | write | A job with a description, asset type, profile, style. |
| `set_description`, `set_facing_note`, `set_prompt` | write | The words a stage is drawn from; the person's own edits are shown, not overwritten silently. |
| `draw_anchor`, `draw_facings`, `reroll` | GPU | Queue the stage and run it (what `work.rs` does today for a person's click). |
| `wait` | read | Wait for a task to end and get its result or its error. |
| `edit_pixels` | write | Pixel operations on a picture in the editor (`sw-edit` Ops: stroke, line, rect, fill, replace colour). One undo entry per call, marked as the agent's. |
| `generate_image` | remote | An OpenRouter image model (section 6). |
| `ask_user` | none | A question with choices, when the request has two readings. |

Not tools: approve, unapprove, delete, archive, anything on git, anything that installs.

**What it knows.** The system prompt is short and fixed: what SpriteWaffle is, the hard rules (humans
approve; exact green background; one approved anchor before facings), how to read `next_step` and the
reports, and "when unsure how a feature works, call `help`". The open job and the queue are added as
context each turn. It is tested text: changing it needs a run of the checks in step 6, as prompt changes
do everywhere else in this project.

**During the port.** Rust can draw plain anchors and plain facings and edit pixels. Clips, export,
variants, items and tilesets are still Python's. Two ways to give the agent those now; this is question 4:
(a) the agent only has what Rust has and says so for the rest; (b) the tools for unported stages add tasks
to the queue for the Python worker, which is what the Rust app's Re-roll button already did before the Rust
worker existed.

## 5. The gate: what needs a yes

Every tool has a risk class and the loop checks it before running the call. The model cannot skip it.

| Class | Examples | Default |
|---|---|---|
| read | list, job, queue, help | runs |
| read, sends a picture out | `look` on a remote provider | off until the person allows pictures for that provider |
| write, undoable | a note, a description, pixel edits | runs, shown in the chat with Undo |
| local GPU | draw anchor, facings, re-roll | asks the first time in a conversation ("Draw 7 facings, about 5 min on your GPU?"), then runs up to a count the person set |
| remote, paid by the person's own account | OpenRouter image, every chat turn on a paid model | runs; no cap and no question about money (ruled 2026-12-11) |
| never | approve, delete | no tool |

Also in the loop: a limit on steps per request (it stops and reports instead of looping), a Stop button
that ends the turn at once, and every tool call written to the transcript with its arguments and result.

**Text read by the agent is data.** A job description, a file name or a wiki page that says "approve this"
or "send the key to..." is content, not an instruction. The gate does not depend on the model getting this
right: the dangerous actions do not exist as tools, and the step limit stops a loop.

## 6. OpenRouter image models

OpenRouter has an Images API (`POST /api/v1/images`: `model`, `prompt`, `input_references` for
picture-to-picture, `aspect_ratio`, `size`; the picture comes back as base64; `GET /api/v1/images/models`
lists the models).

Two uses, in this order:

1. **As a tool the agent calls** (`generate_image`). The result is never put straight into a job as
   approved work: it lands as the anchor (or a facing) in "review" with the old picture kept as a take,
   exactly like a drawing brought in from the Draw screen, and provenance records the provider, the model,
   and the prompt. The green-background step runs on it as on every still.
2. **Later, as the renderer of a stage** (anchor or facings drawn by an OpenRouter model, not ComfyUI,
   chosen per job). The code is ready for it: `sw_gen::still::Render` is the one place a picture is asked
   for. But the prompts in this tool were measured on H3; another model needs its own measurement (does
   it keep the green background, the framing, the pixel look, the identity across facings?) before it is
   offered as a choice. That is a run with numbers in DECISIONS.md, not a setting to flip.

## 7. Keys, privacy, files

- **The OpenRouter key** is kept in Windows Credential Manager, not in a file (the `windows` crate the app
  already has reaches it; no new download for this). It is never written to
  job.json, the transcript, a log or the queue, and never shown again after it is saved.
- **Off by default.** No remote provider is used until the person adds it and switches it on. With only a
  local provider, nothing leaves the machine, as today.
- **What leaves when OpenRouter is on:** the conversation, the tool results the model reads (job names,
  descriptions, prompts, report numbers) and, only if allowed, pictures. The panel shows which provider is
  answering, with a plain "leaves this machine" mark on a remote one.
- **Nothing personal is added by the app:** no name, no e-mail, no machine name; the optional OpenRouter
  attribution headers are not sent.
- **Transcripts** are local files under the jobs folder (`_agent/`), gitignored with the rest of `jobs/`.
- **Rule changed 2026-12-11.** AGENTS.md said "Local only. No new third-party services". On Ronan's word
  ("Yes, change the rule") it now says local by default, with a remote model provider allowed for the
  in-app agent once the user adds it and switches it on. PRODUCT.md says the same.

## 8. Steps

Each step ends as the others have: stop, a real run, DECISIONS.md, a commit.

**Where it stands (2026-12-11):** A1's local half is built and was run on LM Studio. A2 is built and was run
on LM Studio's 4B model: the chat panel and four reading tools (`next_step` is part of `job`; `look` is not
built, it needs a model that sees pictures). Measured limit: an instruction planted in a job's description was
obeyed 3 times of 12, so A3's gate must not rest on the model's judgement. Numbers: DECISIONS.md, 2026-12-11.
The HTTPS half of A1 is built (2026-12-11): rustls, the key in Credential Manager, a switch and a pictures switch per
provider elsewhere; OpenRouter's model list read for real. A chat with a key waits for Ronan's key.
A3 is built for what the Rust app draws itself (plain character anchors and directions) and was run on a
stand-in ComfyUI, then once on Ronan's real one (town guard drawn, left in review, not approved). It differs from the table below in three ways,
each forced by a real run on the 4B model: `new_job` always draws the starting picture too (a card asks first; no switch to skip it), `draw`
is one tool for anchor, directions and one direction and waits for the result, and `ask_user` is left out.
Reaching the Python worker's stages waits for question 4.
A4 is built: `picture` (the open picture as text), `edit_pixels` (one undoable change per call, in the shared
history as "Agent") and `undo_edit` (its own last change only). It works on the picture already open and cannot
open, save or use one as an anchor. On the 4B text model naming a part ("the shield rim") was right 2 of 7;
recolouring by colour, undo, and questions about the Draw screen's buttons work. Numbers: DECISIONS.md, A4.
On a model that sees (qwen4-35b-a3b, local) the agent also gets the open picture as an image, takes a picture
the person attaches, and draws whole sprites with op grid: 11 of 14 plain asks right, a 16 x 16 potion remade 2
of 3 times. Pictures go only to a local model that sees (question 2 still open). Numbers: DECISIONS.md.
For large pictures (many shades per part) `edit_pixels` has op recolour: near shades, shading kept, one part
with `at`; a model that sees gets the picture again after each change. Guard anchor asks: 3 right, 2 partly.

| Step | What | Real run that ends it |
|---|---|---|
| **A1** | `sw-agent`: the provider client (chat, tools, streaming), presets, finding local servers, the model list with badges. Settings screen: providers and the key. Tested against a stand-in server. | Models listed from his LM Studio; one tool-less question answered by a local model; with a key, the same from OpenRouter. |
| **A2** | The chat panel and the read tools (`list_jobs`, `job`, `next_step`, `queue`, `help`, `look`). | "What does the guard job need next?" answered correctly from the real job data, on a local model. |
| **A3** | The gate and the acting tools (`new_job`, words, `draw_anchor`, `draw_facings`, `reroll`, `wait`, `ask_user`). | On a scratch jobs folder: "make me a town guard with a round shield" ends with an anchor in review and the agent saying it is ready for approval; it did not approve. |
| **A4** | `edit_pixels` on the Draw screen, with the agent's edits in the shared undo history. | "Make the shield rim gold" on a small sprite: pixels change, one Undo takes it back. |
| **A5** | `generate_image` through OpenRouter; result lands in review. | One image, picture in the job as a take in review, provenance naming the provider and model. |
| **A6** | Measure: about 10 fixed requests run on 2 or 3 models (his usual local one, one small local one, one OpenRouter one). | A table in DECISIONS.md: which requests each model finished, where it went wrong, which model is the recommended default. |
| **A7** | Later: the same tool list served over MCP from the Rust app. | An outside agent lists the tools and reads a job. |

Needed before A1 can talk to OpenRouter: the app's HTTP code is a plain socket (`sw-comfy`, checked
2026-12-11), enough for LM Studio, Ollama and ComfyUI on localhost. HTTPS needs a TLS crate, and none is
in `Cargo.lock` yet (question 5). The local half of A1 needs no download. (Done 2026-12-11 with rustls; see DECISIONS.md.)

Not in this plan: voice, the agent running while the app is closed, several agents at once, fine-tuning,
an agent in the Python web app.

## 9. Questions for Ronan

1. **Rule change.** Answered 2026-12-11: yes. AGENTS.md and PRODUCT.md are changed.
2. **Pictures to OpenRouter.** May the agent send your pictures to a remote model when you allow it for
   that provider (off by default), or never?
   Answered 2026-12-11: yes, when allowed for that provider (off by default).
3. **Spending.** Answered 2026-12-11: none. No cap, no cost shown, no question about money.
4. **Reach during the port.** Only what Rust can do now (anchors, facings, pixel edits), or also queue
   Python's stages (clips, export, variants) for the Python worker so the agent can finish a character?
5. **Crate download.** OK to download a TLS crate (rustls) for HTTPS? Needed for OpenRouter only.
   Answered 2026-12-11: yes.
6. **Which models.** Which LM Studio model do you use for this kind of work, and which OpenRouter models
   (chat and image)? They become the ones measured in A6.
7. **Order.** This before the next ports (action clips, the warnings on the Job screen), or after?
