# Does extra work rescue the hardest answers?

## What changed at the difficult end

The two models got fewer answers right as the tasks got harder. Adding a plan and a team helped Gemma on the intermediate ice problem, where the direct answer missed a phase change. On the hard biased-witness question, the direct answer found the correct probability and the planned team's first answer lost it. A difficulty label alone did not predict which question would benefit.

![Substantive passes by domain difficulty for each model and workflow](quality-frontier.svg)

Each cell below is the number of substantive passes out of four at seed 211. Each tier contains one programming, one probability, one physics and one writing question.

| Model | Workflow | Anchor | Intermediate | Hard |
| --- | --- | ---: | ---: | ---: |
| Gemma 4 E2B | Direct | 4 | 2 | 1 |
| Gemma 4 E2B | Skill + expansion | 3 | 1 | 1 |
| Gemma 4 E2B | Plan + team | 4 | 3 | 0 |
| LFM3 Omni | Direct | 2 | 0 | 0 |
| LFM3 Omni | Skill + expansion | 2 | 0 | 0 |
| LFM3 Omni | Plan + team | 2 | 0 | 0 |

Across **both seeds on the four hard questions**, Gemma passed 1/8 directly, 2/8 with skill plus expansion and 0/8 with the planned team. LFM passed 0/8 in all three conditions. The eight runs repeat four questions. This raises a narrower and more useful possibility than a general improvement at high difficulty: a workflow can rescue a particular failure repeatedly or intermittently while leaving other hard failures untouched.

Calibration also matters. Of the five questions Gemma failed on both preliminary direct attempts, the planned team rescued one at the held-out seed and tied on four failures. Its team lost one answer on the five questions Gemma had passed twice in calibration. Adding the skill and expansion lost both of the questions where Gemma had passed once in calibration. These small bands can identify candidate tasks for further testing. They are too small to set an automatic difficulty threshold.

**A hard sequential problem also benefited.** On the biased-witness probability question, Gemma's skill plus expansion returned the correct fraction, 3/11, on both evaluation seeds. On seed 211 the direct answer had already found 3/11 and included an unrequested derivation, so the improvement was in delivery. On seed 307 the direct answer concluded 17/33, so this time enhancement genuinely recovered a wrong answer. The planned team missed the probability on both seeds. Giving the exact-arithmetic worksheet evaluator support for the model's decimal and symbolic syntax also recovered the seed-307 answer using the existing model output.

**One hard, divisible question showed a repeatable win within a specific setup.** The dispatch needed six minutes of overlapping crew coverage, a supplier probability of 3/4 and an arrival time of 00:34. Gemma gave one correct field in each direct answer. Three workers, each given one clause, a fixed value envelope and deterministic assembly, delivered all three fields on both seeds. The ordinary team, planned team and ten-call nested team each passed 0/2. LFM passed 0/2 in every dispatch condition that it ran.

Two controls put that result in perspective. With three **whole-question samples** per seed, none of Gemma's six samples got the coverage calculation right. Voting on complete answers and voting by field each passed 0/2. In a separate experiment using the *same* typed field tasks and answer budget for both arms, workers with full context got 4/6 fields and workers with only their clause got 3/6. Neither assembled a complete answer. The first result shows that one concrete workflow can rescue a hard request. The follow-up leaves the cause open and shows how sensitive the win was to its implementation. [Matched context pilot and research](quality-next-experiments.md) · [Pilot outputs and token counts](../tools/quality_trials/results/field-context-pilot.json)

## How difficulty was measured

This experiment asks two different questions. Does enhancement help on questions designed to be hard? Does it help on questions this *particular model* struggles to answer directly? A question can be hard for one model and routine for another. Research on inference-time compute found that the value of extra work depends on both the prompt’s difficulty and the model. [Snell et al., ICLR 2025](https://proceedings.iclr.cc/paper_files/paper/2025/hash/1b623663fd9b874366f3ce019fdfdd44-Abstract-Conference.html)

Some vendor graphs put **inference compute** on the horizontal axis and score on the vertical axis. Spindle’s question calls for a different plot, with **task difficulty** on the horizontal axis and separate lines for each workflow. A rise with more thinking tokens on a math benchmark motivates the test. It cannot tell us which of Spindle’s prompts a local model will solve with a team. [Anthropic on extended thinking](https://www.anthropic.com/news/visible-extended-thinking) · [OpenAI on learning to reason](https://openai.com/index/learning-to-reason-with-llms/)

The [twelve original questions](../tools/quality_trials/frontier_tasks.py) form four families. Each higher tier adds a dependency or constraint that the preceding solution cannot handle.

| Family | Anchor | Intermediate | Hard |
| --- | --- | --- | --- |
| SQLite scheduling | First and last booking per room | Union of nested and touching bookings | Intervals covered by two distinct crews while crew membership changes |
| Conditional probability | Two gold counters from one urn | Infer which urn after seeing two gold | Correct for a biased witness when urn choice and the draw are both uncertain |
| Thermal equilibrium | Mix two masses of liquid water | Determine whether all ice melts | Remove only liquid after phase equilibrium, add steam, and determine the second equilibrium |
| Creative writing | A signal visibly changes a boat’s course | Show a brass key mistaken for payment and then used to silence a bell | A four-line acrostic harbor log in which two objects support rival explanations, then an action settles the event while leaving motive open |

**Calibration** uses two direct attempts per model and question, at seeds 101 and 149. That assigns questions to coarse 0/2, 1/2 and 2/2 bands before looking at any evaluation outcome. These counts describe the calibration attempts. Two samples do not establish the model’s true probability of success.

**Comparison** uses a separate seed, 211, for every tier. Each model answers directly, with a skill plus focused expansion, and with a plan, two specialists and a final synthesis. On the four hard questions it also tries expansion alone, the skill alone and a plan alone. An additional held-out seed, 307, repeats the three main workflows on every hard question. This second seed tests repeatability on the same questions. It does not add four independent questions.

**Domain tools** get their own comparisons. A SQL development fixture returns concrete counterexamples to a failing query. The hidden scorer uses different fixtures, including nested intervals, duplicate bookings, very large endpoints and twelve seeded schedules. For math and physics the model can instead compile the statement into named intermediate expressions. A restricted exact-arithmetic calculator runs the sheet and reports parsing or runtime errors without consulting an answer key. Urn probabilities are graded against exhaustive enumeration, and the heat-balance reference retains exact quantities until the requested rounding step.

The separate **dispatch control** gives the team a fair opportunity to parallelize. A harbor supervisor needs the minutes of double coverage with overlapping workers, a supplier posterior, and the earliest arrival after a midnight transfer. Each can be checked without the others. The study compares one model, a plan, a three-worker team, a planned team, ten calls in a nested team, and isolated workers with deterministic assembly. Both an exact three-field pass and individual correct fields are recorded. For Gemma, two subsequent controls use three direct samples at the study seed and offsets of 1,000 and 2,000. Both voting methods use identical samples. Call counts match the isolated workers. Token totals are free to vary. Each whole-answer voting record contains the three underlying public answers.

**Writing** has a separate form score and a three-point content score. A full pass requires both the requested form and all three content points. On the pier scene the criteria are setting, a plausible causal response to the bell, and a visible ending. On the key scene they are the mistaken payment, a physical way the key silences the bell, and a reversal communicated through action. On the harbor log they are both objects providing evidence for the rival readings, an observable resolution that preserves ambiguity about motive, and a coherent, distinctive log voice.

Two AI readers graded anonymous final texts independently. They agreed on the exact content score for 20 of 32 unique texts and on full credit for 30 of 32. Neither reader gave full credit to any of the 16 hard harbor mysteries. Switching to the second reader changed one plotted point: LFM's direct anchor rose from 2/4 to 3/4. Every other plotted result, including the hard tiers, stayed the same. Both ratings are in the archive so readers can inspect the disagreements.

## Reading the results

A **rescue** is a pass when the matched direct answer failed. A **regression** is a failure when the matched direct answer passed. Both-failed and both-passed pairs stay in the denominator. The rightmost point of the chart is four designed-hard questions. Each task moves it by one. The calibration-band tables offer a separate view of the same runs. Neither view estimates the vendors’ own benchmark curves.

The primary chart scores **substance**. A correct final probability still counts if the model adds a derivation. For code, one identifiable fenced query can be executed even when surrounded by prose. For physics, the numeric result must be correct. For fiction, all three editorial criteria must be met. A second, **strict** view also requires the requested answer format. This distinction matters for the witness problem. During calibration Gemma derived the correct probability, 3/11, and then explained it despite the request for a fraction alone. A later workflow that simply strips that explanation earns credit only in the strict delivery comparison.

For the broader matrix of skills, prompt expansion, planning, independent reviews, executable feedback and nested workers, see the [workflow comparisons](quality-workflows.md).

## Reproduction

The [answer archive](../tools/quality_trials/results/frontier-2026-12-04.jsonl.gz) contains 234 model, question, seed and treatment combinations over 13 questions, including the dispatch control. It includes the actual final answers, grades, seeds and model digests. The report command prints every transition for every model and difficulty band. The full run uses local Ollama only.

```shell
python tools/quality_trials/frontier_report.py
python tools/quality_trials/frontier_report.py --strict
python tools/quality_trials/frontier_report.py --reader second
python tools/quality_trials/frontier_study.py --models lfm3-omni:latest gemma4:e2b --out target/frontier-repeat
python tools/quality_trials/replay.py --matrix tools/quality_trials/results/frontier-2026-12-04.jsonl.gz --model gemma4:e2b --out target/frontier-repeat
python tools/quality_trials/plot_frontier.py
```

The replay command also runs the subsequent voting controls recorded for the chosen model. Newly generated stories need a fresh reading against the rubric. The published archives contain the original grades.
