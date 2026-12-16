# Wake word: обзор на декабрь 2026

Исследование для «Рикардо» после v28 (`docs/WAKE-WORD.md`, решение 56).
Исходная точка: microWakeWord MixedNet с нуля, около одного подтверждённого
ложного срабатывания в сутки, слабое место — тихая речь, синтетические
позитивы Piper звучат плохо, идёт сбор реальных срабатываний станции.

Цифры взяты из источников как есть. Большинство бенчмарков авторские,
независимых сравнений на русском нет ни у кого.

## 1. Модели и фреймворки

| Вариант | Что это | Русский | Лицензия | Подходит нам |
|---|---|---|---|---|
| microWakeWord (текущий) | TFLite MixedNet, стриминг, обучение на признаках | любой язык, зависит от данных | Apache-2.0 | да, уже на станции |
| openWakeWord | замороженный speech embedding Google + маленький DNN | через данные | код Apache-2.0, модели CC BY-NC-SA | хуже microWakeWord по FP |
| livekit-wakeword (апрель 2026) | тот же фронтенд, что у openWakeWord, голова conv-attention | через VoxCPM TTS (30 языков) | Apache-2.0 | идея головы полезна, рантайм Python/ONNX |
| Phoneme open-vocabulary (HF, 2026) | слово задаётся текстом, без обучения, ESP32-S3 | не проверено | см. карточку | нет: автор сам пишет о слабых безударных звуках |
| ZP-KWS (arXiv 2606.20106) | фонемный энкодер + speaker encoder ~0.9M, незнакомые слово и диктор | исследование | статья CC BY 4.0, код на GitHub | как второй каскад-верификатор |
| EdgeSpot (ICASSP 2026) | few-shot BC-ResNet, 128k параметров | исследование | код не подтверждён | нет |
| Picovoice Porcupine | коммерческий, есть русский | да | free tier, по сообщению на форуме HA, отключён 30.06.2026 | нет |

livekit-wakeword на своём наборе «hey livekit» (15 000 позитивов, 45 084
негатива, ~25 ч) сообщает: openWakeWord DNN — 8,5 FP/ч при recall 68,6 %,
их conv-attention — 0,08 FP/ч при 86,1 %. Набор и TTS свои, поэтому это
довод в пользу временной attention-головы, а не повод менять стек.

Вывод: замены microWakeWord, которая лучше на русском и влезает в станцию,
за 2025–2026 не появилось. Выигрыш ищется в данных и, возможно, во втором
каскаде, который проверяет только кандидатов выше порога.

Источники:
- [microWakeWord](https://github.com/OHF-Voice/micro-wake-word), [ESPHome micro_wake_word](https://esphome.io/components/micro_wake_word/)
- [livekit-wakeword (GitHub)](https://github.com/livekit/livekit-wakeword), [PyPI](https://pypi.org/project/livekit-wakeword/), [блог](https://livekit.com/blog/livekit-wakeword), [docs](https://docs.livekit.io/agents/multimodality/audio/wakeword/)
- [openWakeWord README](https://raw.githubusercontent.com/dscripka/openWakeWord/HEAD/README.md)
- [ZP-KWS, arXiv 2606.20106](https://arxiv.org/html/2606.20106), [EdgeSpot, arXiv 2601.16316](https://arxiv.org/html/2601.16316)
- [Phoneme wake word](https://huggingface.co/IOTEverythin/phoneme-wake-word)
- [Picovoice pricing](https://picovoice.ai/pricing), [форум HA: отключение free tier](https://community.home-assistant.io/t/fyi-picovoice-confirmed-free-tier-accesskeys-will-stop-working-after-june-30-2026/1012744)
- [How to get a wake word model in 2026](https://dev.to/buguatec/how-to-get-a-wake-word-model-in-2026-3amo)

## 2. Генерация голоса

Синтетика нужна не как основной позитив, а для двух вещей: разнообразие
голосов (гости, дети) и негативы, похожие на «Рикардо» по звучанию.

| TTS | Русский | Управление манерой | Голоса | Лицензия / ToS | Цена |
|---|---|---|---|---|---|
| Qwen3-TTS (0.6B/1.7B, январь 2026) | да | текстовая инструкция стиля, VoiceDesign | клон по 3 с референса, голос по описанию | Apache-2.0 | бесплатно, GPU |
| VoxCPM2 (2B) | заявлено 30 языков | control prompt, voice design | клон + дизайн | Apache-2.0 | бесплатно, GPU |
| F5-TTS Russian (fine-tune) | да, сильный | слабое | клон по референсу | CC BY-NC-SA 4.0 | бесплатно, личное использование |
| ESpeech-TTS-1 RL-V2 | да | слабое | клон | Apache-2.0 (по обзору Habr) | бесплатно |
| Silero v5 ru | да | нет шёпота | ~5 голосов | CC BY-NC 4.0 | бесплатно, CPU |
| Fish Audio API | да | эмоции, теги | большая библиотека | ToS проверить | ~15 $ за 1 млн байт UTF-8 (кириллица — 2 байта на символ) |
| ElevenLabs | да | теги, шёпот | большая библиотека | запрет использовать выход для конкурирующих продуктов, Prohibited Use Policy | подписка |
| Yandex SpeechKit | родной | TTS-разметка, роли | около десятка голосов | договор Yandex Cloud | 400–1320 ₽ за 1 млн символов по разным источникам |

Арифметика: 1000 клипов «Рикардо» ≈ 7–10 тыс. символов. Даже у платных API
это копейки; ограничение не цена, а число разных голосов и ToS. Регистрацию и
оплату в рамках исследования не делал.

Самое ценное для нас — Qwen3-TTS и VoxCPM2: открытые веса, Apache-2.0,
русский, клонирование и дизайн голоса текстом. Сотни голосов можно сделать
описанием («пожилой мужчина, тихо, устало») без записей чужих людей. Шёпот
как отдельный стиль в источниках не подтверждён, его надо проверить на
20 клипах до массовой генерации. Тихую речь честнее делать аугментацией
уровня и дистанции, чем просить TTS говорить тихо.

Источники:
- [Qwen3-TTS (Simon Willison)](https://simonwillison.net/2026/Jan/22/qwen3-tts), [GIGAZINE](https://gigazine.net/gsc_news/en/20260123-qwen3-tts-family-opensource)
- [VoxCPM2 (PyPI)](https://pypi.org/project/voxcpm), [arXiv 2606.06928](https://arxiv.org/html/2606.06928)
- [F5-TTS Russian](https://huggingface.co/hotstone228/F5-TTS-Russian), [Habr: открытые русские TTS](https://habr.com/ru/articles/991844)
- [Silero models](https://github.com/snakers4/silero-models), [silero на PyPI](https://pypi.org/project/silero)
- [Fish Audio pricing](https://docs.fish.audio/developer-guide/models-pricing/pricing-and-rate-limits)
- [ElevenLabs Terms](https://elevenlabs.io/terms)
- [SpeechKit pricing](https://yandex.cloud/ru/docs/speechkit/pricing), [TTS-разметка](https://yandex.cloud/ru-kz/docs/speechkit/tts/markup/tts-markup)

### Аугментация

- RIR: симуляция pyroomacoustics с поглощением воздуха, частотно-зависимыми
  материалами и ray tracing дала до 35,8 % относительного улучшения против
  простого image-source на far-field KWS. Плюс реальные RIR (MIT, BUT ReverbDB).
- Шум: SNR от −5 до 20 дБ, в том числе фон квартиры и музыка самой станции
  после AEC, которую уже пишет Pulsar.
- Тихая речь: случайное ослабление позитива на 10–30 дБ перед смешиванием
  и дистанция 2–5 м в RIR. Это прямой ответ на слабое место v28.
- Аугментировать в том же тракте, что слышит детектор: PCM после AEC
  станции, как в wake-events.

Источники: [Bezzam et al., arXiv 2006.02774](https://arxiv.org/pdf/2006.02774), [SoundSpaces 2.0](https://arxiv.org/pdf/2206.08312)

## 3. Реальные записи вместо синтетики

Прямой цифры «сколько реальных позитивов достаточно» в источниках нет.
Ориентиры:
- livekit валидирует на 15 000 позитивов, но синтетических.
- Few-shot работы (EdgeSpot) обходятся 10 примерами, но точность при 1 % FAR
  73–82 %, для станции этого мало.
- Howl и Deepgram: негативы важнее позитивов, соотношение около 1:10,
  оценка при фиксированном FP/ч; наивная модель без майнинга негативов
  давала 85 % ложных принятий.
- Майнинг hard examples (Microsoft, ICASSP 2020) снизил пропуски на 45–58 %
  относительно при 1 ложном/ч.

Рецепт для нас:
1. Позитивы — станционные `hit`, по умолчанию верные, ложные владелец
   переворачивает кнопкой. Добавить `miss` («не услышала»): это ровно те
   тихие обращения, которых не хватает. Цель — 300–500 реальных позитивов
   владельца плюс 50–100 от других людей в доме.
2. Каждый реальный позитив размножать аугментацией ×20–50 (уровень, RIR,
   шум, музыка станции).
3. Piper убрать из позитивов, когда реальных станет больше ~300.
   Клонированные голоса Qwen3/VoxCPM оставить долей 10–20 % только ради
   чужих голосов.
4. Негативы: подтверждённые ложные и `near` выше 0.5 — в отдельный пул с
   повышенным весом. TTS-негативы — фонетические соседи («Ричард»,
   «рикошет», «Икардо», «тир Карло», «Риккардо» из ТВ).
5. Делить по дням, как сейчас (70/15/15), и мерить recall отдельно на
   тихих `miss`.

Источники: [Howl, arXiv 2008.09606](https://arxiv.org/pdf/2008.09606), [Deepgram: naive wake word](https://deepgram.com/learn/naively-training-a-wake-word-model-from-scratch), [Microsoft, ICASSP 2020](https://www.microsoft.com/en-us/research/uploads/prod/2020/04/ICASSP2020_Max_pooling_KWS.pdf)

## 4. Рекомендация

| # | Что | Затраты | Эффект |
|---|---|---|---|
| 1 | Аугментация уровня и дистанции позитивов (ослабление 10–30 дБ, RIR 2–5 м, музыка станции) в текущем `finetune.py` | 1–2 дня, бесплатно | прямо по тихой речи |
| 2 | Сбор `miss`/`hit` и замена Piper-позитивов реальными при ≥300 | недели сбора, бесплатно | без артефактов TTS, recall на реальном голосе |
| 3 | Qwen3-TTS или VoxCPM2 на WSL GPU: 200–500 голосов дизайном + фонетические негативы | 2–3 дня, бесплатно | чужие голоса и FP |
| 4 | Второй каскад: маленький верификатор (conv-attention как у livekit или фонемный как ZP-KWS) только для кандидатов выше порога | 1–2 недели, проверить CPU станции | меньше FP без потери recall, можно опустить основной порог |
| 5 | Платные API (SpeechKit, Fish Audio) | единицы долларов, регистрация и ToS | только если пункт 3 не даст разнообразия |

Начать с пункта 1 на текущем датасете: только он бьёт по тихой речи сразу и
не ждёт новых данных. Обучение с нуля, выбор эпохи тем же протоколом против
v28. Параллельно копить `miss` и реальные позитивы для пункта 2.

Не делать: переход на openWakeWord, Porcupine или текстовые few-shot движки.
По источникам нет признаков, что они лучше на русском, а интеграция в Pulsar
дорогая.
