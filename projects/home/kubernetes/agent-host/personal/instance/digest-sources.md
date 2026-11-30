# Источники личного дайджеста

Справочник к watch `digest` в `agent.yaml`. У раннера есть только веб-поиск,
поэтому каждый источник дан с подсказкой для запроса. Порядок внутри темы —
по ценности сигнала: сначала первоисточники, затем агрегаторы. В промпт
попадают только домены; этот файл — полная версия с причинами выбора.

Общий приём: `site:<домен>` плюс ключевое слово темы и месяц/год, затем
общий поиск по заголовку найденного сюжета для подтверждения вторым
источником. Выдача поиска часто без дат: дату проверять в самой статье.

## 1. AI для разработки

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| Anthropic News | anthropic.com/news | EN | релизы Claude, первоисточник | `site:anthropic.com/news` |
| Claude release notes | support.claude.com, docs.claude.com | EN | changelog приложений, API, Claude Code | `site:docs.claude.com release notes` |
| OpenAI News | openai.com/news | EN | GPT, Codex | `site:openai.com/index` |
| Google DeepMind / Google AI blog | blog.google/technology/ai, deepmind.google | EN | Gemini, Jules, AI Studio | `site:blog.google Gemini` |
| Google Developers Blog | developers.googleblog.com | EN | Gemini API, инструменты | `site:developers.googleblog.com` |
| GitHub Blog / Changelog | github.blog | EN | Copilot, агенты GitHub | `site:github.blog changelog copilot` |
| JetBrains AI blog | blog.jetbrains.com/ai | EN | Junie, AI Assistant | `site:blog.jetbrains.com/ai` |
| Mistral, xAI, DeepSeek, Qwen | mistral.ai/news, x.ai/news, api-docs.deepseek.com/news, qwenlm.github.io | EN | открытые и альтернативные модели | `site:mistral.ai/news` |
| Simon Willison's Weblog | simonwillison.net | EN | ежедневный разбор релизов моделей и агентов, высокий сигнал | `site:simonwillison.net` |
| Latent Space | latent.space | EN | инженерный взгляд на AI-инструменты | `site:latent.space` |
| The Decoder | the-decoder.com | EN | быстрая и аккуратная лента AI-новостей | `site:the-decoder.com` |
| Хабр, хаб «Искусственный интеллект» | habr.com | RU | русскоязычные разборы и переводы | `site:habr.com нейросеть` |

## 2. Программирование

### Android и Kotlin

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| Android Developers Blog | developer.android.com/blog (с октября 2026 вместо android-developers.googleblog.com) | EN | платформа, Compose, Android Studio, Android CLI | `site:developer.android.com/blog` |
| Android Studio release notes / AndroidX releases | developer.android.com/studio/releases, developer.android.com/jetpack/androidx/versions | EN | версии IDE, AGP, Jetpack | `site:developer.android.com androidx release` |
| Kotlin Blog | blog.jetbrains.com/kotlin | EN | релизы Kotlin, KMP, Compose Multiplatform | `site:blog.jetbrains.com/kotlin` |
| Android Weekly | androidweekly.net | EN | еженедельная подборка, библиотеки | `site:androidweekly.net issue` |
| Kotlin Weekly | kotlinweekly.net, mailchi.mp/kotlinweekly | EN | еженедельная подборка Kotlin | `"Kotlin Weekly" issue` |
| ProAndroidDev | proandroiddev.com | EN | статьи практиков, разборы релизов | `site:proandroiddev.com` |
| Релизы авторов библиотек | github.com/ZacSweers (Metro), github.com/square, github.com/coil-kt, github.com/google/dagger, zacsweers.dev, jakewharton.com | EN | анонсы DI, сетевых и UI-библиотек | `site:github.com <repo> releases` |
| GitHub Trending Kotlin | github.com/trending/kotlin | EN | новые популярные репозитории | `github trending kotlin` |
| Хабр, хабы Android и Kotlin | habr.com | RU | русскоязычные статьи | `site:habr.com Kotlin` |

### Общая разработка

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| Hacker News | news.ycombinator.com | EN | что обсуждает индустрия сегодня | `site:news.ycombinator.com` |
| GitHub Trending | github.com/trending | EN | трендовые репозитории всех языков | `github trending` |
| The Pragmatic Engineer | newsletter.pragmaticengineer.com | EN | индустрия и инженерные практики | `site:pragmaticengineer.com` |
| TLDR | tldr.tech | EN | ежедневная выжимка tech и dev | `site:tldr.tech` |
| The New Stack | thenewstack.io | EN | инфраструктура, языки, релизы | `site:thenewstack.io` |
| InfoQ | infoq.com | EN | анонсы фреймворков и платформ | `site:infoq.com news` |
| Хабр | habr.com | RU | крупнейшая русская dev-площадка | `site:habr.com/ru/news` |

## 3. Безопасность

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| CISA KEV и advisories | cisa.gov | EN | официальный список эксплуатируемых уязвимостей | `site:cisa.gov known exploited` |
| BleepingComputer | bleepingcomputer.com | EN | быстрые и точные новости о взломах и уязвимостях | `site:bleepingcomputer.com` |
| The Record | therecord.media | EN | журналистика Recorded Future | `site:therecord.media` |
| Krebs on Security | krebsonsecurity.com | EN | расследования | `site:krebsonsecurity.com` |
| SecurityWeek | securityweek.com | EN | уязвимости и патчи вендоров | `site:securityweek.com` |
| Google Project Zero / Threat Intelligence | googleprojectzero.blogspot.com, cloud.google.com/blog/topics/threat-intelligence | EN | первоисточник исследований | `site:googleprojectzero.blogspot.com` |
| Android Security Bulletin | source.android.com/docs/security/bulletin | EN | ежемесячные патчи Android | `site:source.android.com security bulletin` |
| Ars Technica Security | arstechnica.com/security | EN | понятные разборы | `site:arstechnica.com security` |
| SecurityLab | securitylab.ru | RU | новости ИБ, в том числе российских сервисов | `site:securitylab.ru/news` |
| Хабр, хаб «Информационная безопасность» | habr.com | RU | отчёты исследователей, Positive Technologies, Kaspersky | `site:habr.com уязвимость` |
| Securelist (Kaspersky) | securelist.ru, securelist.com | RU/EN | исследования угроз | `site:securelist.ru` |
| Codeby, xakep.ru | xakep.ru | RU | новости взломов и утечек | `site:xakep.ru` |

## 4. Крупные компании и люди

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| The Verge | theverge.com | EN | главные события big tech | `site:theverge.com` |
| TechCrunch | techcrunch.com | EN | компании, сделки, руководители | `site:techcrunch.com` |
| Reuters Technology | reuters.com/technology | EN | факты о компаниях и людях | `site:reuters.com technology` |
| Bloomberg Technology | bloomberg.com/technology | EN | корпоративные события | `site:bloomberg.com technology` |
| Ars Technica | arstechnica.com | EN | взвешенная подача | `site:arstechnica.com` |
| CNews | cnews.ru | RU | бизнес IT в России | `site:cnews.ru` |
| РБК Технологии | rbc.ru/technology_and_media | RU | компании и рынок | `site:rbc.ru technology` |
| 3DNews | 3dnews.ru | RU | оперативный перевод мировых новостей | `site:3dnews.ru` |
| Хабр Новости | habr.com/ru/news | RU | новости индустрии | `site:habr.com/ru/news` |

## 5. Умные устройства, Xiaomi и HyperOS

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| Xiaomi официально | mi.com/global/hyperos, x.com/Xiaomi | EN | графики прошивок, анонсы | `site:mi.com HyperOS` |
| XiaomiTime | xiaomitime.com | EN | трекинг прошивок и устройств Xiaomi | `site:xiaomitime.com` |
| Xiaomiui | xiaomiui.net | EN | ранние сборки и утечки HyperOS | `site:xiaomiui.net` |
| MIUIROM | miuirom.org | EN | версии прошивок по моделям | `site:miuirom.org HyperOS` |
| Notebookcheck | notebookcheck.net | EN | частые и проверенные заметки о HyperOS и устройствах | `site:notebookcheck.net Xiaomi` |
| GSMArena | gsmarena.com | EN | анонсы и характеристики смартфонов | `site:gsmarena.com` |
| Android Authority | androidauthority.com | EN | Android-устройства, обновления | `site:androidauthority.com` |
| 9to5Google | 9to5google.com | EN | Pixel, Android, Wear OS | `site:9to5google.com` |
| Gizmochina | gizmochina.com | EN | китайские бренды | `site:gizmochina.com Xiaomi` |
| Mi92 | mi92.ru | RU | русскоязычный трекер Xiaomi и HyperOS | `site:mi92.ru HyperOS` |
| iXBT | ixbt.com | RU | новости и обзоры устройств | `site:ixbt.com Xiaomi` |
| 4PDA | 4pda.to | RU | новости гаджетов и прошивки | `site:4pda.to` |

## 6. Умный дом

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| Home Assistant blog | home-assistant.io/blog | EN | ежемесячные релизы, первоисточник | `site:home-assistant.io/blog` |
| CSA newsroom | csa-iot.org/newsroom | EN | Matter, Zigbee | `site:csa-iot.org Matter` |
| Thread Group | threadgroup.org | EN | спецификации Thread | `site:threadgroup.org` |
| Matter Alpha | matteralpha.com | EN | новости экосистемы Matter | `site:matteralpha.com` |
| The Verge Smart Home | theverge.com | EN | анонсы Google, Amazon, Apple | `site:theverge.com smart home` |
| Android Central Smart Home | androidcentral.com | EN | Google Home и устройства | `site:androidcentral.com smart home` |
| matter-smarthome.de | matter-smarthome.de/en | EN | Matter-устройства | `site:matter-smarthome.de` |
| Zigbee2MQTT releases | github.com/Koenkk/zigbee2mqtt | EN | поддержка новых устройств | `zigbee2mqtt release` |
| iXBT Live, умный дом | ixbt.com/live | RU | обзоры устройств, Aqara, Xiaomi | `site:ixbt.com умный дом` |
| Хабр, хаб «Умный дом» | habr.com | RU | самоделки и интеграции | `site:habr.com умный дом` |

## 7. Компьютерное железо

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| Tom's Hardware | tomshardware.com | EN | CPU, GPU, утечки с проверкой | `site:tomshardware.com` |
| TechPowerUp | techpowerup.com | EN | GPU, база характеристик | `site:techpowerup.com` |
| VideoCardz | videocardz.com | EN | GPU-анонсы первыми | `site:videocardz.com` |
| Notebookcheck | notebookcheck.net | EN | ноутбуки, мобильные чипы | `site:notebookcheck.net laptop` |
| Phoronix | phoronix.com | EN | Linux, драйверы, процессоры | `site:phoronix.com` |
| 3DNews | 3dnews.ru | RU | новости и обзоры железа | `site:3dnews.ru` |
| iXBT | ixbt.com | RU | тесты видеокарт и процессоров | `site:ixbt.com` |
| Overclockers.ru | overclockers.ru | RU | железо и рынок в России | `site:overclockers.ru` |

## 8. Игры

| Источник | Домен | Язык | Чем полезен | Подсказка |
| --- | --- | --- | --- | --- |
| Студии первоисточники | cdprojekt.com, thewitcher.com, 4a-games.com.mt | EN | официальные даты и переносы ожидаемых игр | `site:thewitcher.com` |
| VGC | videogameschronicle.com | EN | точные новости индустрии, даты и переносы | `site:videogameschronicle.com` |
| IGN | ign.com | EN | анонсы и трейлеры AAA | `site:ign.com` |
| Eurogamer | eurogamer.net | EN | новости и аналитика, EU-фокус | `site:eurogamer.net` |
| Game Informer | gameinformer.com | EN | эксклюзивы и подтверждения от студий | `site:gameinformer.com` |
| StopGame | stopgame.ru | RU | русскоязычные новости игр | `site:stopgame.ru` |
| Игромания | igromania.ru | RU | новости и анонсы | `site:igromania.ru` |

Игровое железо (консоли, GPU) брать из тем 7 и 4.

## Исключено

- Фермы перепечаток и кликбейт: агрегаторы без авторства, SEO-сайты
  «лучшие X года», телеграм-зеркала вместо первоисточника.
- AnandTech закрыт в 2024 году.
- android-developers.googleblog.com больше не обновляется: блог переехал на
  developer.android.com/blog.
