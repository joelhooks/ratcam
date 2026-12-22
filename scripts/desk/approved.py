"""One clip's words: every spoken line, how the voice is told to say it, and every word on a card, approved together by the owner.

The approval is for one exact text. Change a word, in the tool or by hand, and it no longer counts.
The tools can't tell who said yes, so the approval carries a reference someone can look up.
"""
import json
import re

from common import Refused, one_line, read, sha256, write

FILE = 'words.json'


def digest(words):
    return sha256(json.dumps([words['lines'], words['cards']], ensure_ascii=False, sort_keys=True).encode())


def load(folder):
    if not (folder / FILE).is_file():
        raise Refused(f'{folder.name} has no words file; call words_draft with the script and every card word')
    return read(folder / FILE)


def is_approved(words):
    return bool(words['approval']) and words['approval']['sha256'] == digest(words)


def entries(name, items, most):
    if not isinstance(items, list) or not 1 <= len(items) <= most or not all(isinstance(i, dict) for i in items):
        raise Refused(f'{name} must be a list of 1 to {most} entries')
    return items


def respell(text, swaps):
    """What the voice is given, and which stretch of it stands for which stretch of the approved line."""
    spots = []
    for swap in swaps:
        word, spoken = one_line('word', swap.get('word'), 100), one_line('as', swap.get('as'), 200)
        hits = [m.start() for m in re.finditer(r'(?<!\w)' + re.escape(word) + r'(?!\w)', text)]
        if len(hits) != 1:
            raise Refused(f'"{word}" is in "{text}" {len(hits)} times; respell a word or phrase that appears once, exactly as written')
        spots.append((hits[0], hits[0] + len(word), spoken))
    said, spans, at = '', [], 0
    for a, b, spoken in sorted(spots):
        if a < at:
            raise Refused(f'two respellings overlap in "{text}"')
        said += text[at:a]
        spans.append((a, b, len(said), len(said) + len(spoken)))
        said, at = said + spoken, b
    return said + text[at:], spans


def given(line):
    """The words the voice is given for an approved line. Never anything the owner did not see."""
    return respell(line['text'], line.get('respell', []))


def for_owner(words):
    """Exactly what the owner is saying yes to."""
    out = ['He says:']
    for i, line in enumerate(words['lines'], 1):
        out.append(f'{i}. {line["text"]}' + (f' (source: {line["source"]})' if line['source'] else ''))
        if line.get('respell'):
            out.append(f'   To get that said right, the voice is given: {given(line)[0]}')
    out += ['', 'On screen:'] + [f'- {" / ".join(c["text"])} (source: {c["source"]})' for c in words['cards']]
    return '\n'.join(out if words['cards'] else out[:-1] + ['No words on screen.'])


def draft(folder, lines, cards, fits):
    """Save the words. `fits` returns a card's text as it will be drawn, or refuses it."""
    spoken = []
    for i, line in enumerate(entries('lines', lines, 200), 1):
        text = one_line(f'line {i}', line.get('text'), 600)
        source = one_line(f'the source for line {i}', line.get('source'), 500, optional=True)
        if re.search(r'\d', text) and not source:
            raise Refused(f'line {i} has a number in it, so it needs a source')
        swaps = [dict(word=one_line('word', s.get('word'), 100), **{'as': one_line('as', s.get('as'), 200)})
                 for s in (entries(f'respell for line {i}', line['respell'], 20) if line.get('respell') else [])]
        respell(text, swaps)            # refuses one that can't be placed
        spoken.append(dict(text=text, source=source, **({'respell': swaps} if swaps else {})))
    shown = []
    for i, card in enumerate(entries('cards', cards, 60) if cards else [], 1):
        shown.append(dict(text=fits(card.get('text')), source=one_line(f'the source for card {i}', card.get('source'), 500)))
    words = dict(clip=folder.name, lines=spoken, cards=shown, approval=None)
    old = read(folder / FILE) if (folder / FILE).is_file() else None
    if old and is_approved(old) and digest(old) == digest(words):
        words = old                     # the same words are still approved
    write(folder / FILE, words)
    return dict(clip=folder.name, sha256=digest(words), approved=is_approved(words), for_owner=for_owner(words))


def approve(folder, sha, reference, now):
    words = load(folder)
    if sha != digest(words):
        raise Refused('those are not the words in the file now; send the owner the current text and use its sha256')
    words['approval'] = dict(sha256=sha, reference=one_line('reference', reference, 500), at=now.isoformat())
    write(folder / FILE, words)
    return dict(clip=folder.name, sha256=sha, approved=True)


def agreed(folder):
    """The approved words and their hash, from one read, or a refusal."""
    words = load(folder)
    if not is_approved(words):
        raise Refused(f"the words for {folder.name} are not approved, or changed since they were. "
                      'Get the owner\'s OK on the exact text, then call words_approve')
    return digest(words), words


def still(folder, sha):
    """Refuse unless the words approved now are the ones a job started with."""
    if agreed(folder)[0] != sha:
        raise Refused(f'other words were approved for {folder.name} while this was running')


def require(folder, text=()):
    """The approved words' hash, or a refusal. `text` is what a card would show."""
    sha, words = agreed(folder)
    if text and list(text) not in [c['text'] for c in words['cards']]:
        raise Refused(f'"{" / ".join(text)}" is not in the approved card words for {folder.name}. '
                      'Use words that are, or add it with words_draft and get a new OK')
    return sha
