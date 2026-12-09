# Privacy: sending the measures

Last updated: 6 December 2026. Also in [Italian](measures-privacy.it.md).

This page is about one thing: the speeds Mango Code can send to our server, when you ask it to. The rest of what the app
connects to (downloads, updates, web search, problem reports) is listed in the Privacy section of the
[README](../README.md#privacy). Your files, your prompts and the model's answers never leave your computer, and never go
in this sending.

## 1. Who is responsible

The data controller is **Federico Anastasi**, who publishes Mango Code. For any question or request about this data, open an
issue at <https://github.com/Federico-Anastasi/mango-code/issues>. Do not write anything about yourself there that you do not
want public: the data below do not need it (see section 9).

## 2. What it is for

In Settings › Computer, Mango Code can measure how fast a model runs on your computer. If you turn on "Send the measures
anonymously", those speeds go to our server, where anyone can look up what a given set of graphics cards, a processor and an
amount of memory reach with a given model. That is all they are used for.

## 3. You decide

- **It is off until you turn it on.** Off, nothing is prepared and nothing is sent, not even after a measure.
- **Before you turn it on, the app shows the lines that would go** (Settings › Computer › "What we send"). You can say no.
- **You can turn it off at any time.** Turning it off withdraws your consent: nothing more is sent, and what was waiting for
  the network is thrown away. What was already sent stays on the server (section 8).

## 4. What is sent

One object for each speed measured. Each object has these fields and no others, and the server refuses any object that has
another:

| Field | What it holds |
|---|---|
| `schema`, `app` | the version of the list of fields, and the version of Mango Code |
| `origin` | `measure` (a row of the measure you ran) or `conversation` (the speeds of one reply of a conversation) |
| `date` | the day, as `YYYY-MM-DD`; no time of day |
| `system` | the name of Windows (`Windows 11`) and its build number |
| `cpu` | the processor's name; its performance cores, efficiency cores and threads; whether it has AVX2, AVX-512 and VNNI |
| `ram` | the memory in GiB, to the nearest; the memory's raw bandwidth as the measure read it, if it was read |
| `gpus` | every graphics card of the computer: name, make (`nvidia`, `amd`, `intel` or `other`), memory in MiB, driver version, and whether it is integrated |
| `model` | a model of the catalog: its key and its quantization. Any other model: its architecture, its quantization if the name is one, and the size of its files; never its name |
| `engine` | the engine's name, version and build (`cpu`, `vulkan`, `cuda-12`...) |
| `place` | which of the cards the model ran on (none: the processor), and the processor's threads when it ran there |
| `context` | the tokens of context the model ran with |
| `speed` | tokens read and written each second, at one or more lengths, with how many tokens, how many times it was repeated and how far apart the repeats were |

Names (processor, cards, system) are cut to letters, digits and a few marks, so that no path or sentence can pass as one.

**Not sent, ever:** your name, your account, the name of the computer or of any folder or file, any path, any text of a
conversation or of a file, any identifier of the computer or of the installation, your address on the network.

When it goes: for each row of your measure that was measured and holds today, once the measure ends (and, for rows already
there, when the app starts or when you turn the sending on); and, for a conversation, one sample the first time a
combination of cards, model, engine and context is seen, taken from the speeds the engine reports for a reply that read at
least 128 tokens and wrote at least 16. A combination already sent is not sent again. If the network or the server does not
answer, the objects wait in a file in Mango Code's data folder on your computer and go later.

## 5. Where the data are

On our server, in Germany, hosted by Hetzner Online GmbH on our behalf. The server is one program with one database file. For
each object it keeps the object as it was sent, the moment it arrived (date and time, to the second) and nothing else of the
request: no address, no header.

## 6. Your address on the network

Like any connection, yours reaches the server with your address. The server does not write it down. It uses it only to limit
how many requests one address can make (30 sending requests an hour and 120 searches a minute): the address is turned into a
fingerprint with a secret chosen at random when the server starts and kept only in memory, and only the fingerprints are
counted. After a restart the counters cannot be tied to the earlier ones.

## 7. What anyone can see

**The lines are public and do not expire.** Anyone can search them, by the exact graphics cards, processor, memory or model,
and read each line whole, with the moment it arrived. Nothing in a line names you, but if your hardware is rare, someone who
knows you have it can recognise it. Send only if you are fine with that.

## 8. Turning it off, and what stays

Turning the sending off stops what comes next. It does not delete what was sent: nothing in the lines tells which ones are
yours, so neither you nor we can pick them out from the rest.

## 9. Legal basis and your rights

The lines do not say who you are, so by themselves they may not be personal data. We treat them under the rules of data
protection all the same. The basis is your **consent** (art. 6.1.a of the GDPR), which you give by turning the sending on and
withdraw by turning it off, at any time; withdrawing does not affect what was done before.

Because we cannot tell which lines are yours, we cannot look you up to give you access, correct or erase them. If you tell us
the hardware of your computer and, if you can, the day, we will look in the public search for the lines that match, and
remove those you say are yours when we are sure they are. You can also object to the processing, or ask us to limit it, by
writing to us as in section 1. You can complain to the data protection authority of your country; in Italy it is the
[Garante per la protezione dei dati personali](https://www.garanteprivacy.it).

We do not sell the data, use them for advertising, or send them to anyone for processing other than the hosting company.

## 10. Changes

If this page changes, the date at the top changes with it. The list of fields in section 4 is the one the app sends today.
