---
title: PPL functions
description: The functions that PPL has besides SQL's, for lists, JSON, text, numbers and dates, with an answer for each.
---

PPL knows [SQL's functions](../sql/#functions) and those on this page. Use them in `eval` and `where`, and in the groups and aggregates of `stats` after an `eval`:

```
source=orders | eval tags = split(tag_line, ',') | where array_length(tags) > 1 | mvexpand tags
```

They are in Edgewit since 26.0.0. A name or a number may stand wherever an example has one.

## Lists

| Call | Answer |
|---|---|
| `array(1, 2.5)` | `[1.0, 2.5]`; numbers and texts together are texts |
| `split('a,b', ',')` | `["a", "b"]`; `''` splits into letters |
| `mvappend(array(1, 2), 3)` | `[1, 2, 3]`, without `null`; of a field every value |
| `array_length(l)` | the number of values |
| `mvindex(l, 0)`, `mvindex(l, -1)` | the first value, the last |
| `mvindex(l, 0, 1)` | the first two as a list; empty when the list is shorter |
| `mvfind(l, 'ban.*')` | the place of the first value that the regular expression finds something in, from 0 |
| `mvjoin(l, '-')`, `mvjoin(l, '-', '?')` | the values as one text, `null` left out or written as `?` |
| `mvdedup(l)` | each value once |
| `mvzip(l, m)`, `mvzip(l, m, '\|')` | pairs as texts: `["a,1", "b,2"]` |

A field with several values is no list to these functions: `array_length(tags)` is a 400. `mvappend(tags)` makes it one.

### An expression for each value

| Call | Answer |
|---|---|
| `transform(array(1, 2), x -> x * 10)` | `[10, 20]` |
| `transform(array(1, 2), (x, i) -> x + i)` | `[1, 3]`; `i` is the place, from 0 |
| `mvmap(l, l * 10)` | the same for a field `l`, which stands for each of its values |
| `filter(array(1, 2, 3), x -> x > 1)` | `[2, 3]` |
| `exists(l, x -> x > 2)`, `forall(l, x -> x > 0)` | whether one value meets the condition, or all |
| `reduce(array(1, 2, 3), 0, (acc, x) -> acc + x)` | `6` |
| `reduce(array(1, 2, 3), 0, (acc, x) -> acc + x, acc -> acc * 10)` | `60` |

The expression may read other fields: `filter(prices, x -> x < budget)`. When such a field is `null`, so is the answer.

## JSON

A path names fields with dots, `{}` stands for every value of a list and `{0}` for the first: `items{}.sku`.

| Call | Answer |
|---|---|
| `json_extract('{"a": [{"b": 1}, {"b": 2}]}', 'a{}.b')` | `[1,2]` |
| `json_extract(j, 'a.b', 'c')` | a list with what each path finds |
| `json_set('{"a": 1}', 'a', 2)` | `{"a":2}`; a new field gets its value as text |
| `json_delete('{"a": 1, "b": 2}', 'a')` | `{"b":2}` |
| `json_append('{"a": [1]}', 'a', 2)` | `{"a":[1,2]}` |
| `json_extend('{"a": [1]}', 'a', array(2, 3))` | `{"a":[1,2,3]}`, each value by itself |
| `json_keys('{"a": 1, "b": 2}')` | `["a","b"]` |
| `json_array_length('[1, 2]')` | `2` |
| `json_object('a', 1, 'b', array('x'))`, `json_array(1, 'x')` | `{"a":1,"b":["x"]}`, `[1,"x"]` |
| `json(j)`, `json_valid(j)` | the text if it is JSON, and whether it is |

Each answer is a text. One that is no JSON gives `null`.

## Text

| Call | Answer |
|---|---|
| `isempty(k)`, `isblank(k)`, `ispresent(k)` | whether `k` is `null` or empty, that or only spaces, not `null` |
| `regexp_match('hello', 'l+')` | `true`: the expression finds something |
| `replace('hello', '(l)', '<\1>')` | `he<l><l>o`; also `regexp_replace`, a regular expression in both |
| `like(k, 'B%', true)`, `k ilike 'b%'` | with or without regard to case; `like` alone disregards it |
| `md5(k)`, `sha1(k)`, `sha2(k, 256)` | digests in hexadecimal |
| `cidrmatch(ip, '10.0.0.0/8')` | whether the address is in the range |

## Numbers and dates

| Call | Answer |
|---|---|
| `max(a, b, 3)`, `min(a, b, 3)` | the largest and the least that are not `null`; numbers come before texts |
| `tonumber('FA34', 16)` | `64052.0`; `null` for a text that is no number |
| `tostring(1234567.891, 'commas')` | `1,234,567.89` |
| `tostring(6500, 'duration')` | `01:48:20`; also `duration_millis`, `hex` and `binary` |
| `strftime(ts, '%Y-%m-%d %H:%M')` | `2024-01-02 03:04`, UTC; also of seconds or milliseconds since 1970 |

`strftime` knows `%a %A %b %B %c %C %d %e %f %F %g %G %H %I %j %k %m %M %p %s %S %T %U %V %w %x %X %y %Y %z %:z %Z %+ %%`, and `%3N`, `%6N` and `%9N` for parts of a second.

## Differences

Some calls that OpenSearch answers with a 500 work in Edgewit. They and the other differences are in the [decision record](https://github.com/viljami/edgewit/blob/main/docs/adr/0415-ppl-functions-of-lists-and-json.md).
