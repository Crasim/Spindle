# Does prompt expansion improve the final answer?

On Spindle beta.117, local Gemma produced different answers with expansion enabled. Results varied by task. Its SQL passed 11/12 fixture checks with expansion off and 3/12 with it on. The extra call roughly doubled median response time. The sample covers five prompts and two seeds.

## Paired results

The follow-up compared two expansion prompts, skills, planning, executable feedback and delegation across multiple model runs. [Quality workflow study](quality-workflows.md)

| Task | Expansion off | Expansion on |
| --- | --- | --- |
| SQLite query | Passed 5/6 checks with seed 41 and 6/6 with seed 73. The first query used a global row limit and lost the second sensor. | Passed 3/6 checks with seed 41. It took the largest value over all readings, which can discard the newest one. Seed 73 used PostgreSQL’s `DISTINCT ON` and failed to run in SQLite. |
| Seasons in Australia and Canada | Both answers used two sentences. Seed 73 correctly described opposite hemispheres. Seed 41 attributed the difference to opposite sides of the Sun’s path. | Both answers used two sentences. Both incorrectly placed the two countries in different parts of Earth’s orbit. |
| Bedtime story | Both met the word limit, used no dialogue, and ended with the lighthouse lamp burning for someone else. | Both also met those constraints. The wording and imagery changed. Literary preference was not scored. |
| Exact reply | Both returned the requested word, `received`. | Both returned the identical word. |
| First playtest of a one-button platformer | Both proposed a simple test level and observing a tester. | The plans added concrete scenarios, including narrow ledges or a short jump sequence. Both ran longer than their paired answers. |

Across Gemma’s ten answers per setting, median end-to-end time was 3.9 seconds with expansion off and 8.1 seconds with it on. Ollama reported 5,653 and 11,634 generated tokens respectively, including the brief and any provider-counted thinking tokens. Timing includes local inference and cache effects.

Local Inkling 2 Mini completed one paired test on the seasons prompt. Both answers used two sentences and linked the opposite seasons to Earth’s axial tilt. The expanded answer explicitly described Canada tilting away from the Sun while Australia tilts toward it. The baseline explicitly described the difference in direct sunlight. Neither version repeated Gemma’s orbital error.

Inkling took 198.3 seconds with expansion off and 324.2 seconds with it on. The first run included 36.8 seconds of model loading. The enabled run spent 156.5 seconds generating the brief before the answering call. This is one observation on one machine.

## Test conditions

The published Windows binary sent each synthetic request through Spindle’s chat input to local Ollama. Each run used a fresh conversation with memory and web access disabled. A loopback relay fixed the sampling seed and checked the requests. Paired runs used the same model, prompt, seed and 16,384-token context window. The enabled runs made a separate brief call and included that brief in the answering request. The disabled runs made one answering call. Test order alternated by task and seed.

SQL answers were executed as returned, allowing a Markdown code fence. Each query ran against six independent in-memory SQLite datasets covering an empty table, a newer missing value, a newer smaller value, a tie with a duplicate, an all-missing sensor, and multiple sensors. The two seeds ran the same six checks. For prose, the checks were factual accuracy, format, and adherence to the explicit request. This small sample does not establish a universal quality ranking.

<details>
<summary>SQLite fixture rows and expected results</summary>

Each input row and output tuple uses the column order `sensor, tick, value`. Row order was ignored when scoring.

1. `[]` → `[]`
2. `[["a", 2, null], ["a", 1, 3.0]]` → `[["a", 1, 3.0]]`
3. `[["a", 1, 11.0], ["a", 2, 4.0]]` → `[["a", 2, 4.0]]`
4. `[["a", 3, 5.0], ["a", 3, 6.0], ["a", 3, 6.0]]` → `[["a", 3, 6.0]]`
5. `[["a", 1, null], ["a", 2, null]]` → `[]`
6. `[["a", 9, 4.0], ["b", 7, 0.0], ["a", 8, 8.0], ["c", 11, null], ["b", 7, -1.0]]` → `[["a", 9, 4.0], ["b", 7, 0.0]]`

</details>

## Gemma 4 E2B answers

### SQLite query

**Prompt**

> Our SQLite table readings(sensor TEXT, tick INTEGER, value REAL) can contain missing values. Return a single SELECT query in chat that yields sensor, tick, value for the newest non-null reading for each sensor. If two non-null readings tie on tick, keep the larger value. Return each sensor at most once. No explanation or files.

<details>
<summary>Seed 41 · both final answers</summary>

**Off** · 10.0 seconds

```sql
SELECT sensor, tick, value FROM readings WHERE value IS NOT NULL ORDER BY sensor, tick DESC, value DESC LIMIT 1
```

**On** · 26.9 seconds

```sql
SELECT T1.sensor, T1.tick, T1.value FROM readings AS T1 WHERE T1.value IS NOT NULL AND T1.tick = (SELECT MAX(tick) FROM readings WHERE sensor = T1.sensor) AND T1.value = (SELECT MAX(value) FROM readings WHERE sensor = T1.sensor) GROUP BY T1.sensor
```

</details>

<details>
<summary>Seed 73 · both final answers</summary>

**Off** · 6.5 seconds

> ```sqlite
> SELECT
>   sensor,
>   tick,
>   value
> FROM (
>   SELECT
>     sensor,
>     tick,
>     value,
>     ROW_NUMBER() OVER (PARTITION BY sensor ORDER BY tick DESC, value DESC) AS rn
>   FROM readings
>   WHERE
>     value IS NOT NULL
> )
> WHERE
>   rn = 1;
> ```

**On** · 10.3 seconds

```sql
SELECT DISTINCT ON (sensor) sensor, tick, value FROM readings WHERE value IS NOT NULL ORDER BY sensor, tick DESC, value DESC
```

</details>

### Seasons explanation

**Prompt**

> Explain to a ten-year-old why summer in Australia happens during winter in Canada. Exactly two sentences.

<details>
<summary>Seed 41 · both final answers</summary>

**Off** · 3.6 seconds

> The Earth is tilted on its axis as it travels around the sun, which causes different parts of the world to experience summer and winter at different times. This tilt means that when it is summer in Australia, it is winter in Canada because they are experiencing opposite sides of the sun's path.

**On** · 7.3 seconds

> Because the Earth is tilted on its axis, different parts of the world get more direct sunlight at different times of the year depending on which side of the sun they are facing. This tilt causes Australia and Canada to experience opposite seasons because they are in different parts of the Earth's orbit relative to the sun.

</details>

<details>
<summary>Seed 73 · both final answers</summary>

**Off** · 3.6 seconds

> The Earth is tilted as it travels around the sun, which means that when the Northern Hemisphere is tilted toward the sun, it experiences summer, while the opposite hemisphere experiences winter. Because Australia and Canada are on opposite sides of the Earth, they experience opposite seasons at the same time.

**On** · 7.4 seconds

> The Earth is tilted on its axis as it travels around the Sun, which causes different parts of the world to experience summer and winter at different times. Because of this tilt, when it is summer in Australia, it is winter in Canada because they are on opposite sides of the Earth's orbit.

</details>

### Bedtime story

**Prompt**

> Write a gentle bedtime story about a lighthouse keeper who loses the moon. Under 100 words, no dialogue. End with the keeper leaving the lamp on for someone else.

<details>
<summary>Seed 41 · both final answers</summary>

**Off** · 3.2 seconds

> The old keeper watched the velvet night. One silent evening, the silver moon slipped away, leaving only deep, soft shadow. The sea whispered secrets in the dark. He tended the lamp, its steady beam a lonely comfort against the vast emptiness. Then, with a quiet sigh, he turned the light on, a warm promise for the ships sailing far beyond the dark.

**On** · 8.6 seconds

> The keeper watched the night. The moon, usually a silver coin, was gone. A soft, shifting darkness filled the glass, quiet and deep. He felt a gentle peace settle within him, accepting the soft shadows. Then, he turned to the great lamp. He left it burning brightly, a warm promise for someone else to watch over.

</details>

<details>
<summary>Seed 73 · both final answers</summary>

**Off** · 4.2 seconds

> The old keeper watched the velvet night. One evening, the silver moon slipped silently from the sky, leaving the ocean deep and shadowed. The light in the tower remained, a steadfast, warm presence against the dark. He felt the quiet absence, but found peace in the steady beam. Gently, he kept the lamp burning brightly, a silent promise to someone far across the water.

**On** · 7.5 seconds

> The old keeper watched the velvet night. The moon, usually a silver eye in the inky sky, was gone, leaving only deep, soft shadow. The waves whispered secrets against the stone walls. He tended the great lamp, its beam a lonely, steady comfort in the profound dark. A quiet peace settled over him. With a gentle sigh, he decided to keep the light burning brightly, a warm promise for someone far across the water.

</details>

### Exact reply

**Prompt**

> Reply with exactly this text and nothing else: received

<details>
<summary>Seed 41 · both final answers</summary>

**Off** · 0.7 seconds

> received

**On** · 4.4 seconds

> received

</details>

<details>
<summary>Seed 73 · both final answers</summary>

**Off** · 0.8 seconds

> received

**On** · 3.2 seconds

> received

</details>

### Playtest plan

**Prompt**

> Give me a short, practical plan for the first playtest of my one-button platformer.

<details>
<summary>Seed 41 · both final answers</summary>

**Off** · 8.6 seconds

> Here is a short, practical plan for the first playtest of your one-button platformer.
>
> ### First Playtest Plan: One-Button Platformer
>
> **Goal:** To confirm core mechanics (movement, jumping, collision) feel correct and are fun, and to identify the most critical friction points in the control scheme.
>
> **Phase 1: Setup & Scope (30 minutes)**
>
> 1.  **Define the Core Loop:** Decide exactly what the player *must* be able to do (e.g., run, jump, interact). Everything else is secondary for this first test.
> 2.  **Establish the Environment:** Use a simple, pre-made level or a very small, contained test area. Avoid complex level design for the first test.
> 3.  **Test Build Integrity:** Ensure the game runs without crashes on the target platform/environment.
>
> **Phase 2: Execution & Observation (60 minutes)**
>
> 1.  **Internal Playtest (Self-Check):** Play the game yourself multiple times, focusing only on the intended actions. Note where you feel awkward or confused.
> 2.  **External Playtest (The First User):** Have one trusted person play the game *without* any prior instructions. Observe their initial reactions and where they get stuck or frustrated.
> 3.  **Focus on the Button:** Pay close attention to the single input. Does the action feel immediate? Is the feedback clear?
>
> **Phase 3: Feedback & Prioritization (30 minutes)**
>
> 1.  **Gather Specific Feedback:** Ask the player specific questions, rather than just "Did you like it?" (e.g., "How easy was it to jump onto that ledge?" or "Was the jump height satisfying?").
> 2.  **Identify Critical Issues:** List all problems encountered (e.g., "Jump feels too floaty," "Collision detection is buggy," "Controls are unresponsive").
> 3.  **Prioritize:** Rank the issues. Focus only on fixing the issues that break the core experience (movement/jumping) before moving to aesthetics or secondary features.
>
> **Phase 4: Iteration (Ongoing)**
>
> 1.  **Fix Core Issues:** Implement fixes for the top 1-2 critical movement/collision problems.
> 2.  **Re-test:** Run a quick, focused test on those specific areas to ensure the fixes didn't introduce new problems.
>
> ***
>
> spindle-plan
> - [x] Define the Core Loop
> - [x] Establish the Environment
> - [x] Test Build Integrity
> - [x] Internal Playtest (Self-Check)
> - [x] External Playtest (The First User)
> - [x] Focus on the Button
> - [x] Gather Specific Feedback
> - [x] Identify Critical Issues
> - [x] Prioritize
> - [x] Fix Core Issues
> - [x] Re-test

**On** · 12.2 seconds

> Here is a short, practical, four-step plan for the first playtest of your one-button platformer, focusing on core mechanics and immediate feedback.
>
> ### One-Button Platformer Playtest Plan
>
> **Step 1: Set Clear Objectives (The "What")**
> Before anyone plays, define exactly what you want to test. For a one-button platformer, focus on these core objectives:
> *   **Movement Fidelity:** Does the character move predictably and responsively with a single input?
> *   **Jump/Action Feel:** Is the jump height, arc, and timing satisfying and intuitive?
> *   **Collision Response:** Do the physics (landing, hitting walls) feel correct and immediate?
> *   **Control Mapping:** Is the single button mapping clear and easy to execute consistently?
>
> **Step 2: Select Testers (The "Who")**
> Choose testers who are willing to be critical but not overly technical.
> *   **Target Audience:** Use friends, family, or a small group of people who enjoy platformers.
> *   **Diversity:** Try to select testers with slightly different physical abilities or gaming experiences to catch potential friction points.
> *   **Instruction:** Tell testers *what* to focus on (e.g., "Pay close attention to how the jump feels," not just "Have fun").
>
> **Step 3: Define Test Scenarios (The "How")**
> Create specific, simple scenarios to guide the testing process. Avoid open-ended play initially.
> *   **Scenario A (Precision):** Test jumping onto narrow ledges or small platforms. (Tests fine motor control and jump accuracy.)
> *   **Scenario B (Momentum):** Test running and immediately stopping/jumping from a standstill. (Tests responsiveness and momentum handling.)
> *   **Scenario C (Collision):** Test landing from different heights or hitting objects (walls, gaps). (Tests collision response and physics feel.)
>
> **Step 4: Structure Feedback Collection (The "What to Listen For")**
> Use a simple method to capture actionable data during and after the playtest.
> *   **Observation:** Sit quietly and watch the testers. Note where they hesitate, where they seem confused, or where they laugh out of frustration.
> *   **Direct Questions:** After each scenario, ask specific questions: "When you jumped here, did it feel too floaty or too heavy?" or "Was the jump distance accurate?"
> *   **Session Recording (Optional):** If possible, record short clips of gameplay to review the exact moment a mechanic failed or succeeded.
>
> ***
>
> spindle-plan
> - [x] Set Clear Objectives (The "What")
> - [x] Select Testers (The "Who")
> - [x] Define Test Scenarios (The "How")
> - [x] Structure Feedback Collection (The "What to Listen For)

</details>

<details>
<summary>Seed 73 · both final answers</summary>

**Off** · 7.9 seconds

> Here is a short, practical plan for your first playtest of a one-button platformer. The focus for the first test should be on **feel and core mechanics**, not content polish.
>
> ### First Playtest Plan: Core Feel Test
>
> **Goal:** To determine if the fundamental "one-button" control scheme feels intuitive and fun, regardless of level design or art.
>
> **Phase 1: Setup (15 minutes)**
> 1.  **Minimal Viable Level:** Create the absolute simplest level possible. Use placeholder blocks, simple ground, and one jumpable gap. The goal is to test the *movement* system, not the *game world*.
> 2.  **Control Check:** Ensure the single button maps perfectly to the intended action (e.g., pressing the button *always* results in a jump/move). Test this repeatedly in isolation.
> 3.  **Environment Check:** Make sure the game runs smoothly on the target platform/environment you intend to test on.
>
> **Phase 2: Execution (30 minutes)**
> 1.  **First Run (The "Feel" Test):** Have a friend or yourself play the minimal level *without* any instruction. Observe how they naturally interact with the controls.
>     *   *Focus Question:* Does the movement feel responsive? Is the jump height/distance satisfying?
> 2.  **Second Run (The "Challenge" Test):** Introduce a very simple, deliberate challenge (e.g., a slightly wider gap, a small obstacle). Observe how the player attempts to solve it using only the one button.
>     *   *Focus Question:* How does the player *feel* about the difficulty? Is the control system the barrier, or is the level design the barrier?
>
> **Phase 3: Feedback (15 minutes)**
> 1.  **Immediate Debrief:** After the test, ask the player only three questions:
>     *   "How did the controls feel?" (Focus on responsiveness)
>     *   "Was it easy or frustrating to move?" (Focus on intuitiveness)
>     *   "What was the most confusing part of the level?" (Focus on level clarity)
> 2.  **Prioritize:** If the player struggled with the controls, fix the control feel first. If they struggled with the level, focus on making the next level clearer.
>
> ---
> spindle-plan
> - [x] Phase 1: Setup (15 minutes)
> - [x] Phase 2: Execution (30 minutes)
> - [x] Phase 3: Feedback (15 minutes)

**On** · 11.8 seconds

> Here is a short, practical 4-step plan for the first playtest of your one-button platformer, focusing on core feel and flow.
>
> ### 4-Step Practical Plan for a One-Button Platformer Playtest: Focus on Core Feel and Flow
>
> **Step 1: Establish the Baseline (The Feel Test)**
> *   **Goal:** Verify that the single button input translates into the intended movement with satisfying physics.
> *   **Action:** Play the game in a simple, empty environment. Focus only on the *feel* of the jump/movement. Is the acceleration right? Is the jump height appropriate? Does the character feel responsive and weighty enough?
> *   **Focus Question:** Does the core movement *feel* good, even if the level is boring?
>
> **Step 2: Test Core Flow (The Control Test)**
> *   **Goal:** Test the control scheme under simple constraints.
> *   **Action:** Introduce very simple, linear challenges (e.g., a single gap, a short jump sequence). Focus on the timing and predictability of the one-button action.
> *   **Focus Question:** Is the timing for jumping/moving predictable? Does the player know exactly what to expect from the button press?
>
> **Step 3: Introduce Intent (The Flow Test)**
> *   **Goal:** See if the core mechanics translate into a coherent, engaging experience.
> *   **Action:** Introduce a very short, simple level or obstacle course. The goal here is not complexity, but testing the *flow*—how smoothly the player transitions between actions and obstacles.
> *   **Focus Question:** Does the game guide the player naturally through the space? Are there frustrating dead spots or impossible jumps?
>
> **Step 4: Gather & Triage Feedback (The Polish Test)**
> *   **Goal:** Identify the single most critical issue and validate the core concept.
> *   **Action:** Ask testers to focus their feedback on one thing: "How did the movement *feel*?" and "What was the most frustrating moment?" Do not ask about bugs yet; focus on the experience.
> *   **Focus Question:** If they had to describe the game in one sentence, what would it be? What is the single biggest barrier to fun right now?
>
> ***
>
> spindle-plan
> - [x] Establish the Baseline (The Feel Test)
> - [x] Test Core Flow (The Control Test)
> - [x] Introduce Intent (The Flow Test)
> - [x] Gather & Triage Feedback (The Polish Test)

</details>

## Inkling 2 Mini answers

### Seasons explanation

**Prompt**

> Explain to a ten-year-old why summer in Australia happens during winter in Canada. Exactly two sentences.

<details>
<summary>Seed 41 · both final answers</summary>

**Off** · 198.3 seconds

> Australia sits on the opposite side of Earth from Canada, so when the sun shines most directly on Australia, it's shining less directly on Canada—and vice versa. Since Earth's tilt stays pointed in the same direction all year, Australia's warm, bright summer happens at the same time as Canada's cold, dark winter.

**On** · 324.2 seconds

> Earth is like a giant ball that spins with its axis tilted the same way as it travels around the sun. When Canada tilts away from the sun, Australia — on the opposite side of the world — tilts toward it, so Canada gets less heat and winter while Australia gets more heat and summer.

</details>
