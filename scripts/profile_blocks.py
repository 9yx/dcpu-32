"""Measure transfer of a fixed profile across executions of the same static guest ELFs."""

from collections import Counter
from dataclasses import dataclass, field
from hashlib import sha256
import json
from pathlib import Path
import struct


@dataclass(frozen=True, order=True)
class Block:
    elf_sha256: str
    file_offset: int
    instructions: int


def executable_segments(path):
    """Return file-backed executable ranges in a guest ELF32 little-endian ET_EXEC."""
    data = path.read_bytes()
    if len(data) < 52 or data[:6] != b'\x7fELF\x01\x01' or struct.unpack_from('<H', data, 16)[0] != 2:
        raise ValueError(f'{path}: expected a static ELF32 little-endian executable')
    phoff, = struct.unpack_from('<I', data, 28)
    entsize, count = struct.unpack_from('<HH', data, 42)
    if entsize < 32 or phoff + entsize * count > len(data):
        raise ValueError(f'{path}: invalid program header table')
    digest = sha256(data).hexdigest()
    for i in range(count):
        kind, offset, va, _, size, _, flags, _ = struct.unpack_from('<8I', data, phoff + i * entsize)
        if kind == 1 and flags & 1:
            if offset + size > len(data):
                raise ValueError(f'{path}: truncated executable segment')
            yield va, offset, memoryview(data)[offset:offset + size], digest


def identify(segments, pc, words):
    code = b''.join(struct.pack('<I', int(words[i:i + 8], 16)) for i in range(0, len(words), 8))
    matches = set()
    for va, offset, contents, digest in segments:
        index = pc - va
        if 0 <= index and contents[index:index + len(code)] == code:
            matches.add(Block(digest, offset + index, len(code) // 4))
    if len(matches) == 1:
        return matches.pop(), None
    return None, 'ambiguous' if matches else 'unmapped'


@dataclass
class Phase:
    weight: Counter = field(default_factory=Counter)
    unknown: Counter = field(default_factory=Counter)

    def coverage(self, ranks, budgets):
        total = sum(self.weight.values()) + sum(self.unknown.values())
        return {
            'retired': total,
            'mapped_blocks': len(self.weight),
            'unmapped_instructions': self.unknown['unmapped'],
            'ambiguous_instructions': self.unknown['ambiguous'],
            'covered_instructions': {
                n: sum(self.weight[key] for key in ranks[:n]) for n in budgets
            },
        }


def read_run(path, segments):
    phases = {'boot': Phase(), 'work': Phase()}
    with path.open() as stream:
        for number, line in enumerate(stream, 1):
            phase, mode, raw_pc, words, raw_count = line.split()
            pc = int(raw_pc, 16)
            count = int(raw_count)
            if count <= 0 or pc % 4 or len(words) % 8 or not words:
                raise ValueError(f'{path}:{number}: invalid guest block')
            block, reason = identify(segments[mode], pc, words)
            weight = count * (len(words) // 8)
            if block is None:
                phases[phase].unknown[reason] += weight
            else:
                phases[phase].weight[block] += weight
    return phases


def analyze(profiles, kernel, users, output_dir, budgets=(16, 64, 256)):
    """Train on all phases of 'train', then score the same ranked set on each run."""
    kernel = Path(kernel)
    segments = {'K': list(executable_segments(kernel)), 'U': []}
    for user in users:
        segments['U'].extend(executable_segments(Path(user)))
    training = read_run(Path(profiles['train']), segments)
    weight = training['boot'].weight + training['work'].weight
    ranks = sorted(weight, key=lambda block: (-weight[block], block))[:max(budgets)]
    output_dir = Path(output_dir)
    with (output_dir / 'frozen-profile.tsv').open('w') as stream:
        stream.write('rank\telf_sha256\tfile_offset\tblock_instructions\ttrain_retired\n')
        for i, block in enumerate(ranks, 1):
            stream.write(f'{i}\t{block.elf_sha256}\t{block.file_offset:#x}\t'
                         f'{block.instructions}\t{weight[block]}\n')
    result = {}
    for name, path in profiles.items():
        phases = training if name == 'train' else read_run(Path(path), segments)
        result[name] = {phase: counts.coverage(ranks, budgets) for phase, counts in phases.items()}
    (output_dir / 'coverage.json').write_text(json.dumps(result, indent=2) + '\n')
    return result
