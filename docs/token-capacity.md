# How Spindle sizes a reply

In a conversation, turn on **Nerd stats** and hover over the output token count under a reply. The breakdown describes the final request in that reply. The number beside the message includes earlier continuation segments.

| Reading | Meaning |
| --- | --- |
| Model context | The size advertised by the model or its serving provider. |
| Loaded context | The allocation the serving runtime reported for this model. It can change when the model reloads. |
| Context | The working window after applying the available limits and your model settings. |
| Estimated input | Messages, images, tool definitions and a small allowance for formatting. The server performs the final tokenization. |
| Output maximum | A published generation limit. “Unreported” means the provider did not supply one. |
| Automatic target | How much output Spindle will ask for when the server accepts a target but does not publish a maximum. |
| Requested | The most output requested for this call after applying the remaining context and any explicit run or client limit. Some providers choose this themselves. |

## How provider formats fit together

The same sizing policy runs across Ollama, Chat Completions, Responses and Messages. It reads three independent quantities from provider metadata. A separate input limit constrains history packing. The shared window must fit both the packed input and the reply. The output limit bounds the reply alone.

Spindle recognizes flat token limits and nested fields such as [Models.dev](https://github.com/anomalyco/models.dev) `limit.context`, `limit.input`, `limit.output` and [LiteLLM](https://docs.litellm.ai/docs/proxy/model_cost_map_fields) `model_info` token fields when a server returns them. This requires no external catalog lookup or new account. Providers that manage output themselves keep control over the generation length.

## Which computer matters?

Spindle asks the machine serving the model. A laptop talking to a desktop or a hosted model can use a window larger than its own GPU could hold. The VRAM figure, when shown, describes where the loaded model resides. It does not predict how many more tokens the machine could fit.

- For local Ollama, Spindle reads the [running models](https://docs.ollama.com/api/ps). When sending a request to an unloaded local model in Auto, it can [preload without a prompt](https://docs.ollama.com/faq) and read the allocation before packing history. This can take time and use memory. Selecting a model alone does not load it. When the allocation remains unknown, Spindle packs conservatively and checks again after generation.
- With a manual Ollama window, Spindle requests that setting up to the reported model limit. The working window also respects the loaded allocation. Cloud routes skip local allocation changes.
- For compatible local servers, Spindle checks slot settings, [LM Studio loaded instances](https://lmstudio.ai/docs/developer/rest/list) and model listings. When several instances share a model key, Spindle uses the smallest reported allocation unless a specific instance is selected.

## How Spindle identifies a quant

The model’s advanced settings show the catalog precision when available. Hover over the output count under a reply with **Nerd stats** on to see the precision used for that request. The runtime may have fresher information than the catalog.

| Reading | Interpretation |
| --- | --- |
| Weights Q4_K_M | The server identified a format, either directly or through a recognized GGUF file type. |
| Weights 4-bit | The server supplied only a bit count. Several formats could match it. |
| Weights Q4_K_M (from name) | Spindle found a delimited format in the filename or tag. Reported metadata takes precedence. |
| KV cache K F16 / V Q8_0 | Keys and values use different formats. A question mark means one is unknown. |
| KV cache unreported | Spindle has no cache precision data. The weight format cannot establish this. |

Capacity measurements stay separate by endpoint, model ID, working window, precision and available revision information. An [Ollama model digest](https://docs.ollama.com/api/tags) can distinguish replacements with the same tag and precision. For [loaded instances](https://lmstudio.ai/docs/developer/rest/list), Spindle checks the selected instance before falling back to model metadata. When a server keeps both the alias and all observable metadata unchanged, Spindle cannot detect a silent replacement. A quant label alone never raises the context or generation limit.

## What happens after a cutoff?

Spindle can continue a partial answer and ask for more room. With no published output maximum, Ollama and supported local servers start with a target between 16,384 and 65,536 tokens, reduced when the prompt leaves less room. Spindle learns from actual length stops with room left in context. Repeated stops below the request are evidence of a possible server limit. The cache stores counts by server, model and working window in memory and expires after 30 minutes of inactivity.

A short successful response establishes only what was returned. It cannot prove how much a model could output. Spindle does not generate long answers to benchmark an account. The 512 KiB reply safeguard, continuation safeguards, explicit budgets, household reserves and provider usage checks still apply. A reply length stop alone does not trigger a wait for an account reset.
