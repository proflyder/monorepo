# Personal digest sources

Reference for the `digest` watch in `agent.yaml`. The runner has only web
search, so each source comes with a query hint. Within a topic, sources are
ordered by signal: primary sources first, then aggregators. Only the domains go
into the prompt; this file is the full version with the reasons.

General method: `site:<domain>` plus the topic keyword and month/year, then a
plain search for the story's headline to confirm it with a second source.
Search results often lack dates: check the date in the article itself.

Russian search hints (for example `site:habr.com нейросеть`) are real queries
for Russian-language sources and stay as they are.

## 1. AI for development

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| Anthropic News | anthropic.com/news | EN | Claude releases, primary source | `site:anthropic.com/news` |
| Claude release notes | support.claude.com, docs.claude.com | EN | app, API and Claude Code changelog | `site:docs.claude.com release notes` |
| OpenAI News | openai.com/news | EN | GPT, Codex | `site:openai.com/index` |
| Google DeepMind / Google AI blog | blog.google/technology/ai, deepmind.google | EN | Gemini, Jules, AI Studio | `site:blog.google Gemini` |
| Google Developers Blog | developers.googleblog.com | EN | Gemini API, tools | `site:developers.googleblog.com` |
| GitHub Blog / Changelog | github.blog | EN | Copilot, GitHub agents | `site:github.blog changelog copilot` |
| JetBrains AI blog | blog.jetbrains.com/ai | EN | Junie, AI Assistant | `site:blog.jetbrains.com/ai` |
| Mistral, xAI, DeepSeek, Qwen | mistral.ai/news, x.ai/news, api-docs.deepseek.com/news, qwenlm.github.io | EN | open and alternative models | `site:mistral.ai/news` |
| Simon Willison's Weblog | simonwillison.net | EN | daily notes on model and agent releases, high signal | `site:simonwillison.net` |
| Latent Space | latent.space | EN | engineering view of AI tools | `site:latent.space` |
| The Decoder | the-decoder.com | EN | fast, accurate AI news feed | `site:the-decoder.com` |
| Habr, AI hub | habr.com | RU | Russian-language analysis and translations | `site:habr.com нейросеть` |

## 2. Programming

### Android and Kotlin

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| Android Developers Blog | developer.android.com/blog (replaced android-developers.googleblog.com in October 2026) | EN | platform, Compose, Android Studio, Android CLI | `site:developer.android.com/blog` |
| Android Studio release notes / AndroidX releases | developer.android.com/studio/releases, developer.android.com/jetpack/androidx/versions | EN | IDE, AGP, Jetpack versions | `site:developer.android.com androidx release` |
| Kotlin Blog | blog.jetbrains.com/kotlin | EN | Kotlin, KMP, Compose Multiplatform releases | `site:blog.jetbrains.com/kotlin` |
| Android Weekly | androidweekly.net | EN | weekly digest, libraries | `site:androidweekly.net issue` |
| Kotlin Weekly | kotlinweekly.net, mailchi.mp/kotlinweekly | EN | weekly Kotlin digest | `"Kotlin Weekly" issue` |
| ProAndroidDev | proandroiddev.com | EN | practitioner articles, release notes | `site:proandroiddev.com` |
| Library author releases | github.com/ZacSweers (Metro), github.com/square, github.com/coil-kt, github.com/google/dagger, zacsweers.dev, jakewharton.com | EN | DI, networking and UI library announcements | `site:github.com <repo> releases` |
| GitHub Trending Kotlin | github.com/trending/kotlin | EN | new popular repositories | `github trending kotlin` |
| Habr, Android and Kotlin hubs | habr.com | RU | Russian-language articles | `site:habr.com Kotlin` |

### General development

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| Hacker News | news.ycombinator.com | EN | what the industry discusses today | `site:news.ycombinator.com` |
| GitHub Trending | github.com/trending | EN | trending repositories, all languages | `github trending` |
| The Pragmatic Engineer | newsletter.pragmaticengineer.com | EN | industry and engineering practice | `site:pragmaticengineer.com` |
| TLDR | tldr.tech | EN | daily tech and dev summary | `site:tldr.tech` |
| The New Stack | thenewstack.io | EN | infrastructure, languages, releases | `site:thenewstack.io` |
| InfoQ | infoq.com | EN | framework and platform announcements | `site:infoq.com news` |
| Habr | habr.com | RU | largest Russian dev site | `site:habr.com/ru/news` |

## 3. Security

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| CISA KEV and advisories | cisa.gov | EN | official list of exploited vulnerabilities | `site:cisa.gov known exploited` |
| BleepingComputer | bleepingcomputer.com | EN | fast, accurate breach and vulnerability news | `site:bleepingcomputer.com` |
| The Record | therecord.media | EN | Recorded Future journalism | `site:therecord.media` |
| Krebs on Security | krebsonsecurity.com | EN | investigations | `site:krebsonsecurity.com` |
| SecurityWeek | securityweek.com | EN | vulnerabilities and vendor patches | `site:securityweek.com` |
| Google Project Zero / Threat Intelligence | googleprojectzero.blogspot.com, cloud.google.com/blog/topics/threat-intelligence | EN | primary research source | `site:googleprojectzero.blogspot.com` |
| Android Security Bulletin | source.android.com/docs/security/bulletin | EN | monthly Android patches | `site:source.android.com security bulletin` |
| Ars Technica Security | arstechnica.com/security | EN | clear explanations | `site:arstechnica.com security` |
| SecurityLab | securitylab.ru | RU | security news, including Russian services | `site:securitylab.ru/news` |
| Habr, security hub | habr.com | RU | researcher reports, Positive Technologies, Kaspersky | `site:habr.com уязвимость` |
| Securelist (Kaspersky) | securelist.ru, securelist.com | RU/EN | threat research | `site:securelist.ru` |
| Codeby, xakep.ru | xakep.ru | RU | breach and leak news | `site:xakep.ru` |

## 4. Big companies and people

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| The Verge | theverge.com | EN | main big tech events | `site:theverge.com` |
| TechCrunch | techcrunch.com | EN | companies, deals, executives | `site:techcrunch.com` |
| Reuters Technology | reuters.com/technology | EN | facts about companies and people | `site:reuters.com technology` |
| Bloomberg Technology | bloomberg.com/technology | EN | corporate events | `site:bloomberg.com technology` |
| Ars Technica | arstechnica.com | EN | balanced coverage | `site:arstechnica.com` |
| CNews | cnews.ru | RU | IT business in Russia | `site:cnews.ru` |
| RBC Technology | rbc.ru/technology_and_media | RU | companies and the market | `site:rbc.ru technology` |
| 3DNews | 3dnews.ru | RU | quick translations of world news | `site:3dnews.ru` |
| Habr News | habr.com/ru/news | RU | industry news | `site:habr.com/ru/news` |

## 5. Smart devices, Xiaomi and HyperOS

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| Xiaomi official | mi.com/global/hyperos, x.com/Xiaomi | EN | firmware schedules, announcements | `site:mi.com HyperOS` |
| XiaomiTime | xiaomitime.com | EN | Xiaomi firmware and device tracking | `site:xiaomitime.com` |
| Xiaomiui | xiaomiui.net | EN | early HyperOS builds and leaks | `site:xiaomiui.net` |
| MIUIROM | miuirom.org | EN | firmware versions per model | `site:miuirom.org HyperOS` |
| Notebookcheck | notebookcheck.net | EN | frequent, checked notes on HyperOS and devices | `site:notebookcheck.net Xiaomi` |
| GSMArena | gsmarena.com | EN | phone announcements and specs | `site:gsmarena.com` |
| Android Authority | androidauthority.com | EN | Android devices, updates | `site:androidauthority.com` |
| 9to5Google | 9to5google.com | EN | Pixel, Android, Wear OS | `site:9to5google.com` |
| Gizmochina | gizmochina.com | EN | Chinese brands | `site:gizmochina.com Xiaomi` |
| Mi92 | mi92.ru | RU | Russian-language Xiaomi and HyperOS tracker | `site:mi92.ru HyperOS` |
| iXBT | ixbt.com | RU | device news and reviews | `site:ixbt.com Xiaomi` |
| 4PDA | 4pda.to | RU | gadget news and firmware | `site:4pda.to` |

## 6. Smart home

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| Home Assistant blog | home-assistant.io/blog | EN | monthly releases, primary source | `site:home-assistant.io/blog` |
| CSA newsroom | csa-iot.org/newsroom | EN | Matter, Zigbee | `site:csa-iot.org Matter` |
| Thread Group | threadgroup.org | EN | Thread specifications | `site:threadgroup.org` |
| Matter Alpha | matteralpha.com | EN | Matter ecosystem news | `site:matteralpha.com` |
| The Verge Smart Home | theverge.com | EN | Google, Amazon, Apple announcements | `site:theverge.com smart home` |
| Android Central Smart Home | androidcentral.com | EN | Google Home and devices | `site:androidcentral.com smart home` |
| matter-smarthome.de | matter-smarthome.de/en | EN | Matter devices | `site:matter-smarthome.de` |
| Zigbee2MQTT releases | github.com/Koenkk/zigbee2mqtt | EN | new device support | `zigbee2mqtt release` |
| iXBT Live, smart home | ixbt.com/live | RU | device reviews, Aqara, Xiaomi | `site:ixbt.com умный дом` |
| Habr, smart home hub | habr.com | RU | DIY builds and integrations | `site:habr.com умный дом` |

## 7. Computer hardware

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| Tom's Hardware | tomshardware.com | EN | CPU, GPU, checked leaks | `site:tomshardware.com` |
| TechPowerUp | techpowerup.com | EN | GPU, spec database | `site:techpowerup.com` |
| VideoCardz | videocardz.com | EN | first with GPU announcements | `site:videocardz.com` |
| Notebookcheck | notebookcheck.net | EN | laptops, mobile chips | `site:notebookcheck.net laptop` |
| Phoronix | phoronix.com | EN | Linux, drivers, CPUs | `site:phoronix.com` |
| 3DNews | 3dnews.ru | RU | hardware news and reviews | `site:3dnews.ru` |
| iXBT | ixbt.com | RU | GPU and CPU benchmarks | `site:ixbt.com` |
| Overclockers.ru | overclockers.ru | RU | hardware and the market in Russia | `site:overclockers.ru` |

## 8. Games

| Source | Domain | Language | Why | Hint |
| --- | --- | --- | --- | --- |
| Studios (primary sources) | cdprojekt.com, thewitcher.com, 4a-games.com.mt | EN | official dates and delays of awaited games | `site:thewitcher.com` |
| VGC | videogameschronicle.com | EN | accurate industry news, dates and delays | `site:videogameschronicle.com` |
| IGN | ign.com | EN | AAA announcements and trailers | `site:ign.com` |
| Eurogamer | eurogamer.net | EN | news and analysis, EU focus | `site:eurogamer.net` |
| Game Informer | gameinformer.com | EN | exclusives and studio confirmations | `site:gameinformer.com` |
| StopGame | stopgame.ru | RU | Russian-language game news | `site:stopgame.ru` |
| Igromania | igromania.ru | RU | news and announcements | `site:igromania.ru` |

Gaming hardware (consoles, GPUs) comes from topics 7 and 4.

## Excluded

- Reprint farms and clickbait: aggregators without authors, SEO "best X of the
  year" sites, Telegram mirrors instead of the primary source.
- AnandTech closed in 2024.
- android-developers.googleblog.com is no longer updated; the blog moved to
  developer.android.com/blog.
