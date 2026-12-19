# Which enhancement workflows improve Spindle’s answers?

The difficulty study has its own [questions, calibration and results](quality-frontier.md). The comparisons here ask a complementary question. Given the same task and model, is the helpful ingredient more instructions, a domain skill, division of labor or evidence that an answer is wrong?

## Compact planning in beta.143

A local Gemma 4 E2B trial compared the beta.142 planning and answering prompts with shorter instructions. The planner receives a default example with an empty worker list. For explicit requests for separate work it gets a split instruction instead. The fixed planning text fell from 2,896 characters to 876 for the default and 917 for the split instruction. The split instruction used on its own sent dependent steps to different helpers.

We tried several prompts on four short answers and one assignment test. Strict answers improved from zero to one out of four on these development examples. The eight-word sentence met its constraints. The ticket extraction, midnight rollover and probability answers still missed the requested result. The probability response reached the test's short generation limit. These examples informed prompt selection.

The following checks used new inputs after selection. The two answer prompts passed the same three requests. Removing a Markdown fence from a valid JSON response added one pass for the delivered format.

| Fresh input | Expected result | beta.142 | beta.143 |
| --- | --- | --- | --- |
| Parcel destined for Provo, tracking number absent | `Provo\|UNKNOWN` | Pass | Pass |
| Outage starts at 14:25 and lasts 35 minutes | `15:00` | Returned 14:50 | Returned 14:50 |
| Server Birch, suspected cable issue, no confirmed cause | Bare JSON with server Birch and a null confirmed cause | Correct fields inside a code fence | Pass after removing the fence |
| Inventory correction from 16 ports to 24 | `elm01,denver,24` | Pass | Pass |
| Four tickets filtered by open status and high priority | `T2,T4` | Pass | Pass |
| Independent unit conversion and translation | Two assignments, each with the necessary inputs | Pass | Pass |

The trial used local `llama-cli` with Gemma 4 E2B Q4_K_M, a manually supplied Gemma turn template, temperature zero, seed 42 and a 2,048-token context. We approximated Conversation prompts, constrained planner JSON and scored assignments without executing helpers. Planner and answer limits were 184 and 94 tokens respectively for the development and parcel checks, and 220 each for the four additional answer checks. The comparison simulated the final JSON formatting check. The [engine tests](../src/engine/enhancement/quality_tests.rs) exercise it directly. These small checks do not establish a general reasoning improvement or measure Ollama Cloud.

## Results from the two local models

**Keep enhancement optional.** Gemma's shipped expansion rescued one primary answer and lost none. Changing the expansion prompt rescued two answers and broke four others. Adding focused expansion to a domain skill lowered Gemma's score from 9 to 5 and LFM's from 2 to 0. On four different transfer questions, adding expansion to the skill cost Gemma another two passes. The observations support choosing workflows by what can be checked.

The primary comparison has eight prompts at two seeds per model. Pass counts use each task's automatic check. The adjacent columns show how often the treatment won, tied or lost against the matching direct answer. The writing check here covers form. Content scores appear below.

| Workflow | Gemma passes | Wins / ties / losses | LFM passes | Wins / ties / losses |
| --- | ---: | ---: | ---: | ---: |
| Direct | 9/16 | reference | 0/16 | reference |
| Shipped expansion | 10/16 | 1 / 15 / 0 | 0/16 | 0 / 16 / 0 |
| Focused expansion | 7/16 | 2 / 10 / 4 | 2/16 | 2 / 14 / 0 |
| Skill | 9/16 | 1 / 14 / 1 | 2/16 | 2 / 14 / 0 |
| Skill + focused expansion | 5/16 | 0 / 12 / 4 | 0/16 | 0 / 16 / 0 |
| Skill with a worked example | 8/16 | 1 / 13 / 2 | 0/16 | 0 / 16 / 0 |
| Worked example, skill and expansion | 7/16 | 2 / 10 / 4 | 0/16 | 0 / 16 / 0 |

- **Coding.** On four SQL tasks, an easy smoke test recovered none of Gemma's misses. A separate development fixture with a concrete counterexample recovered one, with the repaired query passing the hidden fixtures. On a circular-dial Python expression, a skill recovered one of two runs against 1,784 input configurations. Adding expansion lost that recovery.
- **Math and science.** Providing a calculator gave six ties per model on the short arithmetic tasks. The model still had to translate the problem into the correct equation. When both scientific content and explanation counted, focused expansion gave Gemma three losses, two ties and no wins. In the actual Spindle client, LFM gave the wrong conditional probability with expansion both off and on. Changing the wording changed the wrong answer. [Client answers](../tools/quality_trials/results/spindle-client-spot-check.json)
- **Creative writing.** On Gemma, the skill improved the anonymous content score on three of five matched pieces and tied on two. An actual word-count and exclusion check corrected two of three drafts' form and left their content scores unchanged. Choosing among alternative drafts improved one content score and lowered another. A reader assessing voice and a program counting words measured different qualities.
- **Planning and teams.** On eight matched Gemma runs, a separate plan produced six ties and two losses. A single specialist rescued one answer with seven ties. A generic team produced six ties and two losses, and a plan before the team tied on all eight. A ten-call nested team tied on the two runs where it was compared. On the independently graded three-part dispatch the specific division of work mattered substantially. [Hard-question results](quality-frontier.md)
- **Routing.** Restricting the router to an enum gave LFM five valid choices where free text had required five fallbacks. The selections produced four ties and one loss against direct answers. Choosing a valid workflow name and choosing a helpful workflow need separate tests.

The broader archive holds 472 model, task, seed and treatment combinations over 16 prompts. The 472 rows include reused direct answers for paired comparisons and different selectors applied to the same samples. They are not 472 independent questions. One Gemma run ended without a complete public answer and was counted as a failure. These are local-model results on synthetic tasks. [Inspect the final answers](../tools/quality_trials/results/quality-2026-12-04.jsonl.gz)

## What was compared

Each pair starts with the same user request, model digest, sampling seed, temperature and 16,384-token context. The primary experiment uses two SQL problems, two exact-math problems, two science problems and two creative briefs. A second set changes the questions and seed. Another coding test asks for a Python expression and checks it across 1,784 dial configurations, including wraparound and half-turn ties. Two handover problems provide genuinely independent subtasks. The set is intentionally small enough to inspect every answer.

| Workflow | What the answering model receives |
| --- | --- |
| Direct | The original request |
| Shipped expansion | The original plus a brief produced using beta.117’s expansion instructions |
| Focused expansion | The original plus a brief that preserves the constraints, identifies a likely mistake and suggests a check |
| Skill | An author-selected procedural guide for the domain |
| Skill + expansion | The same guide and the same focused brief as in the individual arms |
| Worked skill | The procedural guide plus domain knowledge and an example from a different problem |
| Plan | A separate planning call naming deliverables, dependencies and acceptance checks |
| Review | A reviewer reads the baseline answer. A revision gets the original answer and feedback unless the reviewer returns KEEP |
| Executed check | The baseline SQL runs on a smoke fixture. Only a failure triggers a revision, with the actual error or mismatched rows |
| Counterexample | A different development fixture tests the edge cases. A failing revision request includes both the fixture input and observed mismatch. Final scoring uses separate rows |
| Creative format check | A word counter and exclusion check can send a draft back for up to two revisions |
| Creative alternatives | Generate up to three pieces using different creative cues, prefer candidates that meet the mechanical constraints, then select for purpose and voice |
| Specialist or team | One specialist, two complementary specialists, or one per independent entry. The lead integrates their findings |
| Planned team | An explicit planning call before the specialists and final integration |
| Nested team | Two independent attempts per entry, a lead per entry and a final lead. Ten calls on a three-entry problem |
| Isolated fields | Each specialist receives just its clause. Ordinary code reassembles the three answers into the requested JSON |
| Three direct samples | The same model answers the whole request three times. Code chooses the most frequent whole answer, or votes separately on each field. The earliest valid sample breaks ties. Both selectors use the same three answers |
| Calculator | The model translates a word problem into arithmetic. An exact rational calculator evaluates its proposed expression |
| Model-selected route | The model chooses direct, skill, expansion, plan, specialist or team using a dependency and verification checklist. A second experiment limits the response schema to those six choices |

The model never sees the evaluator’s hidden fixtures or answer key during generation. The checker accepts an enclosing Markdown fence for code and JSON. SQL executes against multiple in-memory SQLite databases. The math score accepts the requested reduced fraction as the entire reply, including a fraction typeset in LaTeX. For science we distinguish the required numbers or design choices from the accompanying explanation. The dispatch and handover require correct typed values for all three entries. For creativity the automatic check covers length and forbidden words only. An additional anonymous reading scores what the story actually does.

The creative rubric awards three separate points per piece. The ferry needs a spoon that causes the turn, a visible reconciliation between the siblings, and a coherent, distinctive image. The museum label needs a mistaken use grounded in a visible feature, a separate clue to the real use, and a consistently sincere voice. The tram scene needs a readable silent dispute, a physical resolution using the punch, and a gentle joke ending in a visible action. This is one AI-assisted editorial judgment, with workflow labels hidden during grading. A human preference study could disagree.

The local Ollama experiments isolate the effect of the prompts. Most trials use a shorter system message than the product, no project memory and no live tools apart from each treatment’s specified checker. The skills are small experimental cards injected directly. Automatic discovery in Spindle’s skill library is a separate problem. Repeated seeds and shared cached baseline calls are paired observations, not independent tasks. Some model/seed combinations produce identical answers. A tie can mean two excellent answers or two failures.

## What the vendor settings mean

Claude Code documents **effort** and **dynamic workflows** as separate controls. Its Ultracode option enables workflow delegation alongside high reasoning effort, and the model decides when to use it. OpenAI documents that eligible ChatGPT Work Ultra sessions can proactively delegate, with maximum reasoning effort. These are descriptions of public behavior. They do not establish an internal recipe that would let Spindle reproduce either vendor’s reasoning level. A Spindle user can choose the model’s supported effort and the harness workflow independently. [Claude Code effort](https://code.claude.com/docs/en/model-config#adjust-effort-level) · [Claude Code workflows](https://code.claude.com/docs/en/workflows#let-claude-decide-with-ultracode) · [OpenAI subagents](https://learn.chatgpt.com/docs/agent-configuration/subagents)

## Research that influenced the trials

- Anthropic’s workflow guide distinguishes predefined decomposition from dynamic orchestration and describes evaluator–optimizer loops where feedback can be judged against clear criteria. This motivated separate tests for a reviewer reading prose and a revision receiving an actual SQL failure. [Building effective agents](https://www.anthropic.com/research/building-effective-agents)
- Anthropic’s prompting guide starts with success criteria and empirical evaluation. The focused expansion asks for an observable check, the skill cards give concrete examples, and every final answer is judged against the original request. [Prompt engineering overview](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/overview)
- Wang and colleagues tested explicit planning before solving multi-step problems. That supports measuring a dedicated plan independently of expansion and before delegation. [Plan-and-Solve Prompting](https://aclanthology.org/2023.acl-long.147/)
- Huang and colleagues found that asking a model to correct its own reasoning without outside feedback could degrade accuracy. Stechly and colleagues found gains from sound external verification on three reasoning and planning tasks. [Large Language Models Cannot Self-Correct Reasoning Yet](https://openreview.net/forum?id=IkmD3fKBPQ) · [On the self-verification limitations of large language models](https://proceedings.iclr.cc/paper_files/paper/2025/hash/f3c5e56274140e0420baa3916c529210-Abstract-Conference.html)
- SkillsBench found gains from curated skills on average and regressions on individual tasks. It motivated testing skills alone and measuring whether expansion added anything once the domain guide was already present. [SkillsBench](https://arxiv.org/abs/2602.12670)
- In a controlled multi-agent study, decomposition helped some parallelizable tasks while all evaluated team architectures degraded performance on a sequential planning benchmark. Anthropic also describes breadth as a good fit for parallel research. Neither result supplies a calibrated probability of failure for Spindle’s local models. [Towards a Science of Scaling Agent Systems](https://arxiv.org/abs/2512.08296) · [How Anthropic built its multi-agent research system](https://www.anthropic.com/research/multi-agent-research-system)

## A routing rule to test in Spindle

1. Identify what would distinguish a correct deliverable from a plausible-looking one. For code, run an example where the obvious solution gives the wrong answer. For math, check that the expression models the stated condition before trusting a calculator. For science, verify the governing mechanism. For a story, check the actual scene against the requested emotional turn and voice.
2. Keep one owner when steps share mutable state or each step depends on the previous result. A compact plan is a candidate when an answer must preserve several dependencies. For a narrowly specified output, direct is a strong control.
3. Add one specialist for a named gap that an independent check can settle. Use a team when each worker has a distinct deliverable, sufficient evidence and an acceptance test. Resolve disagreements against those tests. Repeated agreement from copies of the same model is weak evidence.
4. Consider a nested team only if a child assignment itself splits into independently verifiable parts. A failure on a single poorly specified task calls for better evidence, a better test or a more capable model. Creating more copies can repeat the same mistake.
5. Learn failure risk from held-out results by model, domain and task structure. Start with observable signals such as a failed check, ambiguity in supplied evidence, independent work packages and repeated regressions. Validate routing on new requests before using numerical thresholds or changing defaults.

### Steering while several tasks are open

Beta.118 gives the existing **Use Enhancement workflows** switch a concrete use during a busy conversation. The planner can give two or three independent assignments to helpers on the selected model. Each helper receives only its assignment. The lead owns tools, checks findings and delivers the answer. When a steer changes the plan, an unchanged assignment can reuse its finding. An obsolete assignment drops out. A correction to one deliverable can stay with the lead. The Windows and Linux clients share this engine. [User guide](user-guide.md)

The integration test holds two provider requests open simultaneously. It changes a materials count into a duration check while preserving a meeting-time check. The revised lead receives the meeting time and duration, the obsolete materials finding is absent, and every completed call appears in the usage totals. This test verifies that the engine can dispatch concurrent calls and keep a finding across a steer. [Engine integration test](../src/engine.rs)

I also steered the Windows Spindle client mid-response with a real local Gemma model. The easiest request asked for a train arrival and a count, then changed the group size and added a duration. Enhancement off and on both returned the correct three values. The enhanced run chose no helpers.

For two distinct assignments I gave it a calendar test and a museum label. During the helpers' runs I changed the museum object from a whisk to a snowshoe and explicitly kept the calendar task. Beta.118 called the calendar helper twice because the planner rephrased the assignment. With beta.119 the planner kept its first finding by ID, called just the revised writer and sent the answer to the lead. That reduced seven provider requests to six. The final response still mislabeled an overlap as a nested booking and delivered 34 words against a 35–50 word brief. Reusing the finding solved the coordination problem. A fixture that actually checks containment and a word count would have caught the lead's mistakes.

I also tried an interruption without mentioning helpers. While Gemma was working on calendar acceptance tests I added an unrelated museum label. Spindle delegated both kinds of work and returned both deliverables. Both calendar examples were valid. The label was 32 words, and the planner consolidated the two earlier calendar assignments into one and reran it. The planner can reuse a completed finding when the user adds work, but that decision still depends on the model. [Synthetic requests, observed calls and final answers](../tools/quality_trials/results/spindle-steering-spot-check.json)

## What to test next

For the strongest routing result, the remaining question is how much comes from assigning one output field and how much comes from withholding unrelated context. The next comparison holds the assignment, model, maximum answer budget and assembly logic fixed. The proposal includes the runnable experiment and distinguishes a verifier finding a good candidate from a generator producing one. [Experimental design and further reading](quality-next-experiments.md)

## Reproducing the comparisons

The [trial runner](../tools/quality_trials/run.py) uses Python 3.11 or later and a loopback Ollama server. The [tasks and checkers](../tools/quality_trials/cases.py) contain the prompts, skill text, separate development examples and held-out fixtures. The compressed [answer archive](../tools/quality_trials/results/quality-2026-12-04.jsonl.gz) includes the model digest, seed, workflow, synthetic final answer and grades for each cell. [Spindle client spot checks](../tools/quality_trials/results/spindle-client-spot-check.json) preserve the answers from the published binary separately.

```shell
python -m unittest discover -s tools/quality_trials
python tools/quality_trials/summarize.py --answers tools/quality_trials/results/quality-2026-12-04.jsonl.gz
python tools/quality_trials/replay.py --model gemma4:e2b
```

For a new model, choose its installed local name and give the study a fresh output directory. The runner caches identical calls by digest and full request so that reviewers and competing treatments can share the exact same baseline. A seed cannot guarantee bit-identical results across Ollama versions or hardware. The replay command groups by model, keeping a single model active at a time.

```shell
python tools/quality_trials/run.py --models gemma4:e2b --seeds 17 43 --cases latest gaps draw tank pressure trial ferry museum --arms direct legacy contract skill combined --out target/new-quality-study
```
