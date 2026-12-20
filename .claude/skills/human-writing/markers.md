# Markers of model-written text

Grouped by how much one occurrence proves. Strength assumes a recent model (late 2026); vendors
suppress a well-known tell within months, so dated tells are marked.

## 1. Hard tells: remove every one

- Chat leftovers: "Certainly!", "Here is the revised text", "I hope this helps", "Let me know if
  you'd like...", "Would you like me to...", «Вот список», «Надеюсь, это поможет», «Если хотите, я могу...».
- Placeholders: `[Company Name]`, `INSERT_SOURCE_URL`, `2025-XX-XX`, «[укажите дату]».
- Citation and tool markup: `contentReference[oaicite:1]`, `turn0search0`, `utm_source=chatgpt.com`.
- Knowledge-cutoff and identity lines: "As of my last update", "As an AI language model".
- Markdown in a medium that does not render it (`**bold**` in a plain-text form, `##` in an email).
- Invented references: DOIs, ISBNs, quotes or links that do not resolve.

## 2. Structure tells: rewrite unless the content really has this shape

| Pattern | English | Russian |
|---|---|---|
| Negative parallelism | "It's not just X, it's Y", "not X, but Y" | «Это не просто X, это Y», «это не про X, это про Y», «не X, а Y» |
| Forced triads | "fast, reliable, and scalable" | «быстро, надёжно и масштабируемо» |
| Participle tail that adds a vague reading | "..., highlighting the importance of..." | «..., подчёркивая важность...», chains of деепричастные обороты |
| Inflated significance | "plays a pivotal role", "stands as a testament", "evolving landscape" | «играет ключевую роль», «является неотъемлемой частью» |
| Fake insight before a plain point | "Here's the thing:", "And that's where it gets interesting" | «И вот здесь начинается самое интересное», «И знаете что?», «Хочешь честно?» |
| Chopped fragments for drama | "No noise. No delay. Just results." | «Что оставить. Что выкинуть.» |
| Stock frame of a section | "Challenges and Future Outlook", "Despite these challenges..." | «Несмотря на трудности...», «Перспективы развития» |
| Summary closer | "In conclusion", "Overall", "Ultimately" | «В заключение», «Таким образом», «Подводя итог» |
| Overused "not only... but also" | "not only improves X but also Y" | «не только..., но и...» в каждом абзаце |
| Vague attribution | "Experts argue", "Observers note" | «Эксперты отмечают», «Многие считают» |

## 3. Vocabulary: replace with a plain word or delete

Dated as single words (GPT-4 era; people now use them too), but a cluster still reads as a model:
delve, tapestry, testament, intricate, meticulous, pivotal, underscore, showcase, boast, vibrant,
realm, navigate, landscape, foster, leverage, robust, seamless, multifaceted, commendable, crucial.

Russian stock phrases: «важно отметить», «стоит отметить», «следует подчеркнуть», «в современном мире»,
«давайте разберёмся», «погрузимся», «ключевой», «уникальный», «комплексный подход», «в данном контексте»,
«исходя из вышеизложенного», «ещё один ключевой момент — это», «однако» several times per answer,
empty intensifiers («невероятно удобный»), «Если откликается».

## 4. Layout

- Headings, bold lead-ins and bullet lists on a text short enough to be one paragraph.
- Every bullet starting with a bold label and a colon; emoji as bullet markers.
- Title Case Headings in English; Title Case or colons in Russian headings («Ключевые Преимущества:»).
- Pattern "heading, list, heading, list" with no connecting prose.
- Paragraphs of one sentence each; uniform sentence length (8 to 20 words every time).
- In Russian: straight or English “quotes” instead of «ёлочки», Latin letters inside Cyrillic words.

## 5. Tone

- Flattery and agreement: "Great question!", "You're absolutely right!", «Отличный вопрос!».
- Hedging stacks: "may potentially", "it could be argued that", «может в некоторой степени».
- False balance on a question with a clear answer; "both sides" endings.
- Promotional adjectives about ordinary things: "rich cultural heritage", "nestled", «уникальная атмосфера».
- Generic positive claims instead of facts: «фильм имеет интересный сюжет, который может привлечь внимание».
- Explaining the obvious to the reader; no addressee, no position, no first-hand detail.

## 6. Not tells on their own

- Correct grammar and spelling, consistent «ё», «ёлочки», a proper Russian long dash (it is
  standard typography; only a dash in place of a comma between clauses is suspicious).
- Single words from section 3 in otherwise specific text.
- Em dashes in English: a 2024-2025 tell, now mostly gone from model output. Text with no dashes and
  heavy comma and full-stop use is the newer pattern, so do not strip dashes mechanically.
- Detector scores: they flag non-native writers often (61% of TOEFL essays in one study) and fail
  after paraphrase.

## Sources

Wikipedia "Signs of AI writing" (WikiProject AI Cleanup); Kobak et al., Science Advances 2025
(excess vocabulary in PubMed); Liang et al., ICML 2024 (peer reviews) and Patterns 2023 (detector bias);
Reinhart et al., PNAS 2025 (grammatical features); Russell et al., ACL 2025 (human detectors);
Т—Ж, Мел, Unisender, Habr and vc.ru articles on Russian ChatGPT clichés (2024-2026).
