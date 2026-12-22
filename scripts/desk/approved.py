"""One clip's words: every spoken line and every word on a card, approved together by the owner.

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


def for_owner(words):
    """Exactly what the owner is saying yes to."""
    out = ['He says:']
    out += [f'{i}. {line["text"]}' + (f' (source: {line["source"]})' if line['source'] else '') for i, line in enumerate(words['lines'], 1)]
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
        spoken.append(dict(text=text, source=source))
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


def require(folder, text=()):
    """The approved words' hash, or a refusal. `text` is what a card would show."""
    words = load(folder)
    if not is_approved(words):
        raise Refused(f"the words for {folder.name} are not approved, or changed since they were. "
                      'Get the owner\'s OK on the exact text, then call words_approve')
    if text and list(text) not in [c['text'] for c in words['cards']]:
        raise Refused(f'"{" / ".join(text)}" is not in the approved card words for {folder.name}. '
                      'Use words that are, or add it with words_draft and get a new OK')
    return digest(words)
