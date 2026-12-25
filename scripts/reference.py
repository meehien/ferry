"""Compares two references of all windows (scripts/reference.sh). A pixel more or less is a matter of rounding."""
import sys


def windows(name):
    out = {}
    for part in open(name).read().split("\n== ")[1:]:
        head, _, rest = part.partition("\n")
        # An action can show several pages, one after the other.
        key, n = head, 2
        while key in out:
            key, n = f"{head} ({n})", n + 1
        out[key] = [line for line in rest.split("\n") if line.strip()]
    return out


def parts(line):
    words = line.split(None, 4)
    numbers = []
    while words and words[0].lstrip("-").isdigit() and len(numbers) < 4:
        numbers.append(int(words.pop(0)))
    return numbers, " ".join(words)


def missing(some, others):
    left = [parts(x) for x in others]
    for line in some:
        numbers, text = parts(line)
        near = next((o for o in left if o[1] == text and len(o[0]) == len(numbers) and all(abs(a - b) <= 1 for a, b in zip(o[0], numbers))), None)
        if near is None:
            yield line
        else:
            left.remove(near)


old, new = windows(sys.argv[1]), windows(sys.argv[2])
wrong = [f"{w}: it is not there any more" for w in old if w not in new] + [f"{w}: it is new" for w in new if w not in old]
for w in old:
    if w in new:
        wrong += [f"{w} - {line}" for line in missing(old[w], new[w])] + [f"{w} + {line}" for line in missing(new[w], old[w])]
print("\n".join(wrong))
sys.exit(bool(wrong))
