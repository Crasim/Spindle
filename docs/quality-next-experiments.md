# When should Spindle spend another model call?

On a hard question, two failures look identical to the user. The model might never produce a correct candidate, or it might produce one and lose it during selection or synthesis. Those failures call for different experiments. Spindle’s [workflow study](quality-workflows.md) and [difficulty study](quality-frontier.md) measure what the user ultimately receives.

The proposed recovery trials compare a diagnostic hint, a sourced fact and specialist help. They measure whether Spindle identifies the shortfall and whether the original model can finish independently. [Knowledge recovery and escalation plan](feedback-routing.md)

## What the evidence suggests

| Signal | First comparison to try | What would support the more expensive choice? |
| --- | --- | --- |
| One problem has a checkable answer and several possible approaches | Direct answer, independent samples with a vote, then the same samples ranked by a development check | The selector rescues correct candidates that voting misses, on different test cases |
| Later decisions depend on earlier ones | Give one model a planning call and an answering call. Give the control two independent attempts with a fixed selection rule | The plan improves the final answer on held-out dependencies and preserves already-correct easy answers |
| Deliverables are independent and have explicit output fields | Compare independent whole answers, one named field per worker with full context, and one named field per worker with only its relevant context | More complete deliverables pass. Each helper still has the evidence it needs |
| The user adds a task mid-turn | Keep the existing deliverable and its completion check. Give an independent addition its own assignment. Apply a correction to the assignment it changes | Both deliverables finish, and a superseded result cannot overwrite the corrected one |
| A first draft of a story misses the requested effect | Compare independent drafts and blinded selection with one draft followed by a rubric-guided revision | Blinded readers prefer the result on voice, causality and effect. Count format compliance separately |

These are hypotheses for routing. Message frequency alone says little about whether tasks can be separated. A new request from the user can add an independent task, correct the facts of the current one, or replace it entirely.

- Wang and colleagues sampled multiple solutions and voted on the final answer across arithmetic and commonsense benchmarks. They observed improvements over greedy decoding with the same underlying model. This makes independent samples a necessary control for claims about teamwork. The paper’s results on larger models and questions with a canonical answer give no direct estimate for an open-ended story or a particular local model. [Self-Consistency Improves Chain of Thought Reasoning in Language Models](https://arxiv.org/abs/2203.11171)
- Smit and colleagues compared debate protocols with single-agent, self-consistency and ensemble baselines, including on MMLU and GPQA. They evaluated accuracy, time, tokens and cost. Debate results varied with protocol settings, and tuning changed the ranking. Tune a Spindle routing rule on separate development tasks before comparing it with fixed alternatives. [Should we be going MAD?](https://proceedings.mlr.press/v235/smit24a.html)
- Cobbe and colleagues generated multiple solutions to grade-school math problems and trained a verifier to rank candidates. They showed that selection could improve the delivered answer on GSM8K. In Spindle we can test a cheaper analogue for SQL. Keep candidate queries fixed, rank using public development fixtures and measure accuracy on unseen fixtures. An arithmetic checker or a model agreeing with its own draft has different capabilities from their trained verifier. [Training Verifiers to Solve Math Word Problems](https://arxiv.org/abs/2110.14168)

## An equal-budget follow-up on splitting tasks

The [trial runner](../tools/quality_trials/run.py) already has three-call controls. `vote-whole` and `vote-fields` select from the same three whole-task samples. `isolated` assigns one clause to each worker. Comparing voting with isolated workers changes two things together. Every worker has one job, and unrelated material disappears from its input.

The following A/B changes just the context. **Full** gives each worker all three clauses and explicitly assigns one field. **Isolated** gives each worker the same field, the same shared preamble and only its own clause. Both arms make three calls with paired seeds and the same maximum output allowance. A small piece of code assembles both final answers, removing a lead model’s opportunity to introduce an error. Input lengths intentionally differ. Generated tokens and actual input tokens are reported for each arm.

**Live dispatch pilot.** Local Gemma completed all 12 field requests at evaluation seeds 211 and 307. Neither arm produced an entirely correct dispatch on either seed. Full context got four of six field values right and isolated context got three. At seed 211, isolation corrected the overlap calculation from seven minutes to six and changed the correct arrival of 00:34 to 00:30. Full context gave the correct arrival on both seeds. Each arm used six calls. Full context used 7,862 output tokens and isolated context used 7,616. This is one question repeated twice. The earlier isolated-worker treatment used a different prompt, string response schema and seed assignment, so its wins cannot be attributed to removing unrelated clauses alone. To reproduce this pilot with the block below, use only `("dispatch3",)` and seeds `(211, 307)`. [Recorded field values, scopes and token counts](../tools/quality_trials/results/field-context-pilot.json)

Run this PowerShell block from the repository root with local Ollama running. It makes 36 local calls over three existing prompts and two seeds. It prints the actual assembled answers, pass/fail and token counts. These familiar prompts are a smoke test. To make a routing decision, repeat with fresh prompts and include tasks where multiple fields genuinely share an important fact.

```powershell
@'
import json
import random
import re
import sys

sys.path.insert(0, "tools/quality_trials")
from cases import PROMPTS, check
from run import FIELDS, transfer

model = "gemma4:e2b"
installed = next(m for m in transfer("/api/tags")["models"] if m["name"] == model)
if installed.get("remote_model") or installed.get("remote_host") or "cloud" in model:
    raise ValueError("Select an installed local model.")
print(model, installed["digest"])

for case in ("audit", "handoff", "dispatch3"):
    instructions = PROMPTS[case][1].split("Return only")[0].strip()
    preamble, *clauses = re.split(r"\b[ABC]: ", instructions)
    fields = FIELDS[case]
    assert len(clauses) == len(fields) == 3
    for seed in (401, 997):
        order = ["full", "isolated"]
        random.Random(f"{case}:{seed}").shuffle(order)
        for arm in order:
            answer = {}
            input_tokens = output_tokens = 0
            for i, (key, kind) in enumerate(fields):
                letter = "ABC"[i]
                context = instructions if arm == "full" else f"{preamble}{letter}: {clauses[i]}"
                json_type = kind if kind in ("integer", "number") else "string"
                schema = {"type": "object", "required": [key], "additionalProperties": False,
                          "properties": {key: {"type": json_type}}}
                prompt = f"{context}\nSolve item {letter}. Return only {key} as {kind}."
                reply = transfer("/api/chat", {
                    "model": model, "stream": False, "format": schema,
                    "messages": [{"role": "user", "content": prompt}],
                    "options": {"temperature": 0.4, "seed": seed + i,
                                "num_ctx": 16384, "num_predict": 4096},
                })
                input_tokens += reply.get("prompt_eval_count", 0)
                output_tokens += reply.get("eval_count", 0)
                try:
                    value = json.loads(reply["message"]["content"])[key]
                    answer[key] = None if reply.get("done_reason") == "length" else value
                except (KeyError, ValueError, TypeError):
                    answer[key] = None
            print(json.dumps(dict(case=case, seed=seed, arm=arm, answer=answer,
                                  passed=check(case, json.dumps(answer)),
                                  input_tokens=input_tokens, output_tokens=output_tokens)))
'@ | python -
```

Score one final answer per arm. Count newly correct answers, newly incorrect answers, both correct and both incorrect. Report those four counts separately for each model and difficulty band. Treat seeds as repeated attempts on each question. When the samples differ in quality, comparing the best available candidate with the selected one shows how often a better selector *could* have helped. Keep that upper bound out of the user-visible success score.

For a larger replication, freeze the difficulty bands using independent direct attempts, then reserve fresh questions before tuning. Include cases where isolation discards shared evidence, where one dependency makes a split invalid, and where a correction should cancel earlier work. A route becomes a candidate for wider use when it helps on fresh questions in its intended band and its regressions are understood.
