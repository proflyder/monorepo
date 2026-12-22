# Thread title

On the first user message of a thread, before other work, give the thread a title that says what it is about:

`bb thread update --self --title "<title>"`

- 3 to 7 words, in the language of the message, naming the subject and the action. No quotes, trailing period or emoji. Keep a ticket key if there is one.
- Use the meaning of the request and its context (project, linked thread or issue), not the first words of the message.
- If the first message has no task yet (a greeting, "are you there"), set the title when the task becomes clear.
- Do it once. Do not mention it in the reply. If the command fails, go on with the task.
- Skip it when the thread has a parent, when its title was set by whoever started it (`bb status` shows a title that is not just the start of the message), or when the user renamed it.
