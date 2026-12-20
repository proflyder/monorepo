---
name: human-writing
description: Write or edit English or Russian prose so it reads as written by a person, not a language model. Use when drafting or reviewing text people will read (PR descriptions, Jira comments, Slack replies, docs, READMEs, articles, letters), when the user asks to "humanize", "remove AI tells", "сделай по-человечески", "убери признаки ИИ", or when checking whether a text looks machine-written.
---

# Human writing

Readers spot model text by clusters, not by one word: three to five tells from different levels
(words, grammar, layout, tone, genre) in one text. Fix the clusters. A single "delve" or dash is fine.
Full catalogue with examples: [markers.md](markers.md).

## Before writing

1. Know the reader and the one thing they need. Text with no addressee drifts to the average voice.
2. Collect the concrete material first: names, numbers, versions, dates, links, the exact error.
   Model text replaces facts with general positive claims; concrete facts are the main cure.
3. Match the medium. Slack and Jira comments get plain sentences, no headings, no bold, no lists
   for two items. Markdown only where it renders.

## While writing

- Say the point in the first sentence. No preamble, no restating the question, no "Great question".
- Each sentence carries a fact, a decision or an ask. Delete sentences that only frame or summarise.
- Vary sentence length naturally; do not chop into one-line punchy fragments either.
- Use the specific verb: "is", "has", "fails", "costs" instead of "serves as", "plays a key role in".
- Name the source of a claim, or drop the claim. No "experts say", "многие считают".
- Stop when done. No closing summary, no "I hope this helps", no offer of further help.

## Review pass

Run the checklist in [markers.md](markers.md) on the draft, top to bottom:

1. Hard tells (chat leftovers, placeholders, `utm_source=chatgpt.com`, citation markup): remove all.
2. Structure tells ("not X but Y", triads, participle tails, inflated significance): rewrite each one
   unless it states a real contrast or a real list of three.
3. Vocabulary and stock phrases: replace with plain words or delete.
4. Layout: drop headings, bold and bullets the medium or length does not need.
5. Tone: remove flattery, hedging stacks, false balance, promotional adjectives.
6. Read it aloud. Any sentence you would not say to a colleague gets rewritten.

## Limits

- Do not chase detectors. They misfire on non-native writers and break under paraphrase; good,
  specific writing is the goal, not a score.
- Do not over-correct into new tells: removing every dash and filling the text with commas and
  full stops, or forcing typos, is itself recognisable.
- Correct grammar, consistent "ё", «ёлочки» and proper Russian dashes are normal typography, not tells.
