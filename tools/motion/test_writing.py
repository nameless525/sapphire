"""Who writes what: the key-pose documents are this tool's, and `player.moves.ron` is tuned in place.

`python3 -B -m unittest discover -s tools/motion -p 'test_*.py'`. Everything happens in a temp folder. Nothing here
compares with what's committed, which tuning moves on purpose, and whose poses and blade socket go through each
platform's libm, so what's generated can't be held byte for byte across OSes.
"""
import contextlib
import io
import os
import pathlib
import re
import sys
import tempfile
import types
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import cutscene
import frames
import hero_reactions
import locomotion
import moves


def clips():
    """Each move's clip, as `frames.py` wants it: only its length counts."""
    return {d['name']: types.SimpleNamespace(ticks=sum(d['frames']))
            for d in frames.MOVES + frames.LATER if 'clip' not in d}


class Folder(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = temp.name
        self.stamp = os.path.join(self.folder, 'stamp')
        self.numbers = os.path.join(self.folder, frames.NUMBERS)

    def read(self, path=None):
        with open(path or self.numbers, encoding='utf-8', newline='') as f:
            return f.read()

    def tune(self, text='light_1 hits harder\n'):
        with open(self.numbers, 'a') as f:
            f.write(text)
        return self.read()

    def borrow(self, meta):
        """Names two more models in the sidecar at `meta`'s `also`, as a kind that borrows its clip does (M5 C8,
        C12), and gives back what it now holds."""
        also = '            also: ["2533d8d7-9400-4972-88f3-f99ff9473913", "d24300b3-9034-4deb-8bc9-9b621dc19915"],'
        plain = self.read(meta)
        self.assertNotIn('also', plain)
        rig = '            rig: "6f8a81b6-29c4-485f-b161-847b001d561f",\n'
        with open(meta, 'w', encoding='utf-8', newline='') as f:
            f.write(plain.replace(rig, rig + also + '\n'))
        return self.read(meta)

    def run_tool(self, *args):
        """`moves.py` on this folder, and what it printed."""
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            moves.main(list(args), folder=self.folder, stamp=self.stamp)
        return out.getvalue()


class WritingNumbers(Folder):
    def test_it_writes_a_file_it_doesnt_find_and_again_changes_nothing(self):
        self.assertTrue(frames.write_numbers(self.folder, clips(), self.stamp))
        written, stamped = self.read(), self.read(self.stamp)
        self.assertIn('startup: 7', written)
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp), 'a clean checkout changes nothing')
        self.assertEqual((self.read(), self.read(self.stamp)), (written, stamped))
        paths = (self.numbers, self.stamp, self.numbers + '.meta')
        # A fixed old timestamp proves a no-op does not publish any companion output either.
        for path in paths:
            os.utime(path, ns=(1000000000, 1000000000))
        frames.write_numbers(self.folder, clips(), self.stamp)
        self.assertEqual([os.stat(path).st_mtime_ns for path in paths], [1000000000] * 3)

    def test_crlf_only_is_a_no_op_but_tuning_is_still_protected(self):
        frames.write_numbers(self.folder, clips(), self.stamp)
        path = pathlib.Path(self.numbers)
        data = path.read_bytes()
        self.assertIn('m/s²', data.decode('utf-8'))
        self.assertNotIn(b'\r', data)
        held = data.replace(b'\n', b'\r\n')
        path.write_bytes(held)
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp))
        self.assertIsNone(frames.numbers_note(self.folder, clips()))
        self.assertEqual(path.read_bytes(), held)
        tuned = held.replace(b'startup: 7', b'startup: 8')
        path.write_bytes(tuned)
        with self.assertRaises(SystemExit):
            frames.write_numbers(self.folder, clips(), self.stamp)
        self.assertEqual(path.read_bytes(), tuned)

    def test_it_refuses_a_file_changed_since_it_last_wrote_it(self):
        frames.write_numbers(self.folder, clips(), self.stamp)
        stamped = self.read(self.stamp)
        tuned = self.tune()
        with self.assertRaises(SystemExit) as refused:
            frames.write_numbers(self.folder, clips(), self.stamp)
        said = str(refused.exception.code)
        self.assertIn('nothing was written', said)
        self.assertIn('--force', said)
        self.assertIn('light_1 hits harder', said, 'it shows what would be lost')
        self.assertEqual((self.read(), self.read(self.stamp)), (tuned, stamped))

    def test_it_refuses_a_file_it_never_wrote(self):
        tuned = self.tune()
        with self.assertRaises(SystemExit):
            frames.write_numbers(self.folder, clips(), self.stamp)
        self.assertEqual(self.read(), tuned)

    def test_force_replaces_an_edited_file_and_makes_it_the_tools_again(self):
        frames.write_numbers(self.folder, clips(), self.stamp)
        written = self.read()
        self.tune()
        self.assertTrue(frames.write_numbers(self.folder, clips(), self.stamp, force=True))
        self.assertEqual(self.read(), written)
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp))

    def test_a_change_of_its_own_numbers_goes_through(self):
        frames.write_numbers(self.folder, clips(), self.stamp)
        before = self.read()
        changed = dict(frames.MOVES[0], cues=[('swing', 7)])
        original = frames.MOVES[0]
        frames.MOVES[0] = changed
        self.addCleanup(frames.MOVES.__setitem__, 0, original)
        self.assertTrue(frames.write_numbers(self.folder, clips(), self.stamp), 'the file was as it left it')
        self.assertNotEqual(self.read(), before)

    def test_a_file_tuned_to_what_it_would_write_is_its_own_again(self):
        # Numbers copied into `frames.py` until the two agree: there's nothing left to lose.
        frames.write_numbers(self.folder, clips(), self.stamp)
        self.tune()
        with open(self.stamp, 'w') as f:
            f.write('someone else\n')
        with open(self.numbers, 'w', encoding='utf-8', newline='') as f:
            f.write(frames.numbers_text(clips()))
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp))
        self.tune()
        with self.assertRaises(SystemExit):
            frames.write_numbers(self.folder, clips(), self.stamp)


class TheMovementSection(Folder):
    """How a character moves is tuned in the file, and this tool has no say in it (M2 T2)."""

    def setUp(self):
        super().setUp()
        frames.write_numbers(self.folder, clips(), self.stamp)
        self.written = self.read()
        self.assertIn('run_speed: 6.0', self.written)

    def retune(self, old='run_speed: 6.0', new='run_speed: 7.5'):
        text = self.read().replace(old, new)
        self.assertNotEqual(text, self.read())
        with open(self.numbers, 'w', encoding='utf-8', newline='') as f:
            f.write(text)
        return text

    def test_tuning_it_is_no_edit_of_what_the_tool_owns(self):
        tuned = self.retune()
        stamped = self.read(self.stamp)
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp), 'nothing to write, and no refusal')
        self.assertEqual((self.read(), self.read(self.stamp)), (tuned, stamped))

    def test_write_says_nothing_of_it(self):
        self.retune()
        self.assertNotIn('--write-numbers', self.run_tool('--write'))

    def test_its_own_numbers_change_around_it(self):
        self.retune()
        original = frames.MOVES[0]
        frames.MOVES[0] = dict(original, cues=[('swing', 7)])
        self.addCleanup(frames.MOVES.__setitem__, 0, original)
        self.assertTrue(frames.write_numbers(self.folder, clips(), self.stamp), 'the rest was as it left it')
        self.assertIn('run_speed: 7.5', self.read())
        self.assertIn('(name: "swing", at: 7)', self.read())

    def test_it_refuses_another_edit_and_keeps_the_section_through_force(self):
        self.retune()
        with open(self.numbers, 'a') as f:
            f.write('light_1 hits harder\n')
        tuned = self.read()
        with self.assertRaises(SystemExit) as refused:
            frames.write_numbers(self.folder, clips(), self.stamp)
        self.assertNotIn('run_speed', str(refused.exception.code), "it isn't among what would be lost")
        self.assertEqual(self.read(), tuned)
        self.assertTrue(frames.write_numbers(self.folder, clips(), self.stamp, force=True))
        self.assertEqual(self.read(), self.written.replace('run_speed: 6.0', 'run_speed: 7.5'))

    def test_comments_and_layout_stay_word_for_word(self):
        self.retune('movement: (', '// Fast, for review 1.\n            movement: (\n                // Quicker off the mark.')
        tuned = self.read()
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp))
        self.assertEqual(self.read(), tuned)
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp, force=True))
        self.assertEqual(self.read(), tuned)

    def test_a_short_section_on_one_line_is_kept_too(self):
        section = frames._movement_span(self.written)
        with open(self.numbers, 'w', encoding='utf-8', newline='') as f:
            f.write(self.written[:section[0]] + '            movement: (jump_speed: 5.0),\n' + self.written[section[1]:])
        tuned = self.read()
        self.assertFalse(frames.write_numbers(self.folder, clips(), self.stamp))
        self.assertEqual(self.read(), tuned)

    def test_a_file_without_one_gets_todays_numbers(self):
        section = frames._movement_span(self.written)
        with open(self.numbers, 'w', encoding='utf-8', newline='') as f:
            f.write(self.written[:section[0]] + self.written[section[1]:])
        self.assertTrue(frames.write_numbers(self.folder, clips(), self.stamp), "the rest is the tool's own")
        self.assertEqual(self.read(), self.written)

    def test_only_the_fighters_section_counts(self):
        # Nothing else in a document can be mistaken for it, in a comment or a string or further in.
        text = '// movement: (no)\n(data: (fighter: (name: "movement: (no)", brain: (movement: 1), movement: (a: (b: 1)),\n), ), )'
        start, end = frames._movement_span(text)
        self.assertEqual(text[start:end], 'movement: (a: (b: 1)),')
        self.assertIsNone(frames._movement_span('(data: (moves: [(movement: 1)]))'))
        self.assertIsNone(frames._movement_span('// movement: (no)\n'))

    def test_block_comments_literals_and_crlf_preserve_authored_movement(self):
        noises = [
            '/* [ /* nested ) */ movement: ( */',
            'noise: r###" [ \" movement: ( "###,',
            "noise: '[', other: '\\u{28}',",
            'noise: b"[", other: br#" ) "#,',
        ]
        for noise in noises:
            with self.subTest(noise=noise):
                text = self.written.replace('run_speed: 6.0', 'run_speed: 7.5')
                text = text.replace('        fighter: (', '        fighter: (\n            ' + noise)
                text = text.replace('\n', '\r\n')
                with open(self.numbers, 'w', encoding='utf-8', newline='') as f:
                    f.write(text)
                section = frames._movement_of(text)
                frames.write_numbers(self.folder, clips(), self.stamp, force=True)
                self.assertIn(section, self.read())
                self.assertIn('run_speed: 7.5', self.read())

    def test_malformed_or_ambiguous_input_refuses_even_with_force(self):
        malformed = [self.written + suffix for suffix in ('/* [', 'r#"[', "'x", ']')]
        malformed += [self.written.replace('movement: (', replacement)
                      for replacement in ('movement: (), movement: (', 'movement (', 'movement: [')]
        for text in malformed:
            with self.subTest(text=text):
                with open(self.numbers, 'w', encoding='utf-8', newline='') as f:
                    f.write(text)
                stamped = self.read(self.stamp)
                with self.assertRaises(SystemExit) as refused:
                    frames.write_numbers(self.folder, clips(), self.stamp, force=True)
                self.assertIn('cannot preserve movement', str(refused.exception))
                self.assertEqual(self.read(), text)
                self.assertEqual(self.read(self.stamp), stamped)

    def test_a_neighboring_inline_field_is_not_part_of_movement(self):
        text = '(data: (fighter: (\nmovement: (run_speed: 7.5), brain: (),\n)))'
        start, end = frames._movement_span(text)
        self.assertEqual(text[start:end], 'movement: (run_speed: 7.5),')


def key_rows(text):
    return {int(tick): row for tick, row in re.findall(
        r'^ {12}\(tick: (\d+),(.*?\}\),)$', text, re.MULTILINE | re.DOTALL)}


class TheTool(Folder):
    def test_the_ultimate_chop_carries_every_pose_finger_and_sleeve_weight(self):
        self.run_tool('--write')
        folder = pathlib.Path(self.folder)
        finisher = key_rows(self.read(folder / 'light_3.keypose.ron'))
        ultimate = key_rows(self.read(folder / 'ultimate.keypose.ron'))
        chop, ceremony = moves.light_3(), moves.ultimate()
        for tick in range(11, 20):
            a, b = finisher[tick], ultimate[tick + 46]
            self.assertEqual(a.split("morphs: ")[1], b.split("morphs: ")[1])
            self.assertEqual(b.count('"__sleeve_p8_'), 3)
            if tick in (12, 14, 15, 18):
                self.assertIn('morph_only: true', b)
                self.assertNotIn('pose:', b)
            else:
                self.assertEqual(a, b)
            first, root, angle = chop.sample(tick)
            second, shifted_root, shifted_angle = ceremony.sample(tick + 46)
            self.assertEqual((first.turns, first.hips, root, angle),
                             (second.turns, second.hips, shifted_root, shifted_angle))

        def outside(keys):
            return {t: row for t, row in keys.items() if t < 57 or t > 65}
        self.assertEqual(outside(ultimate), outside(key_rows(moves.ultimate().ron())))

    def test_sleeve_keys_keep_and_interpolate_other_morphs(self):
        move = moves.ultimate()
        keys = {key['tick']: key for key in move.keys}
        keys[57]['morphs'] = {'smile': 0.2}
        keys[59]['morphs'] = {'smile': 0.8}
        rows = key_rows(moves.sleeve_document(move, moves.CHOP_SHIFT))
        for tick, value in [(57, '0.2'), (58, '0.500000000'), (59, '0.8')]:
            self.assertIn(f'"smile": {value}', rows[tick])
            self.assertEqual(rows[tick].count('morphs:'), 1)
        self.assertNotIn('smile', rows[60])
        keys[59]['ease'] = 'Smooth'
        with self.assertRaisesRegex(ValueError, 'linear'):
            moves.sleeve_document(move, moves.CHOP_SHIFT)

    def test_repeated_pose_writes_publish_nothing(self):
        self.run_tool('--write')
        paths = [os.path.join(self.folder, name) for name in os.listdir(self.folder)]
        for path in paths:
            os.utime(path, ns=(1000000000, 1000000000))
        self.run_tool('--write')
        self.assertTrue(all(os.stat(path).st_mtime_ns == 1000000000 for path in paths))

    def test_write_leaves_the_numbers_alone_and_says_when_they_differ(self):
        tuned = self.tune()
        said = self.run_tool('--write')
        self.assertEqual(self.read(), tuned)
        self.assertFalse(os.path.exists(self.stamp))
        for name in frames.IDS:
            self.assertTrue(os.path.exists(os.path.join(self.folder, name + '.keypose.ron')), name)
        self.assertIn('--write-numbers', said)

    def test_write_numbers_and_force_reach_the_file(self):
        said = self.run_tool('--write-numbers')
        self.assertIn('SAPPHIRE_BAKE_MOVES=1 cargo test -p sapphire_pipeline', said)
        self.assertIn('cargo xtask replay --update', said)
        self.assertNotIn('--write-numbers', self.run_tool('--write'), 'nothing to say: they agree')
        written = self.read()

        self.tune()
        with self.assertRaises(SystemExit):
            self.run_tool('--write-numbers')
        self.run_tool('--write-numbers', '--force')
        self.assertEqual(self.read(), written)

    def test_unknown_names_and_flags_fail_before_any_source_write(self):
        for argument in ('--wriet', 'light_9'):
            with self.subTest(argument=argument), self.assertRaises(SystemExit) as refused:
                self.run_tool('--write', argument)
            self.assertIn(argument, str(refused.exception))
            self.assertEqual(os.listdir(self.folder), [])

    def test_a_rewritten_sidecar_keeps_the_models_it_also_cooks_for(self):
        # A kind that borrows a clip names its model in the clip's sidecar (M5 C8, C12): a rewrite keeps it.
        self.run_tool('--write')
        meta = os.path.join(self.folder, 'dodge.keypose.ron.meta')
        plain = self.read(meta)
        borrowed = self.borrow(meta)
        self.run_tool('--write')
        self.assertEqual(self.read(meta), borrowed)
        os.remove(meta)
        self.run_tool('--write')
        self.assertEqual(self.read(meta), plain, 'with no sidecar to keep from, none')

    def test_existing_sidecars_keep_comments_settings_and_original_bytes(self):
        self.run_tool('--write')
        folder = pathlib.Path(self.folder)
        held = {}
        extras = [
            'also: ["d24300b3-9034-4deb-8bc9-9b621dc19915"], // shared\n',
            'events:[(tick:0,name:"swing")],',
            'also:[\n"d24300b3-9034-4deb-8bc9-9b621dc19915",\n],contacts:(ticks:4),',
        ]
        for name, settings in zip(frames.IDS, extras):
            path = folder / (name + '.keypose.ron.meta')
            text = self.read(path).replace('rig:', settings + ' /* rig: "wrong", */ rig:')
            if name == 'light_2':
                text = ''.join(text.splitlines())
            held[path] = text.replace('\n', '\r\n').encode()
            path.write_bytes(held[path])
            os.utime(path, ns=(1000000000, 1000000000))
        for _ in range(2):
            self.run_tool('--write')
            for path, data in held.items():
                self.assertEqual(path.read_bytes(), data)
                self.assertEqual(path.stat().st_mtime_ns, 1000000000)

    def test_bad_sidecars_stop_before_writing_any_player_clip(self):
        path = pathlib.Path(self.folder) / 'ultimate.keypose.ron.meta'
        original = moves.sidecar(path, frames.IDS['ultimate'])
        for bad in [original.replace(moves.RIG_ID, 'wrong').encode(),
                    original.replace(frames.IDS['ultimate'], 'wrong').encode(),
                    original[:-3].encode(), b'\xff']:
            path.write_bytes(bad)
            with self.assertRaisesRegex(SystemExit, path.name):
                self.run_tool('--write')
            self.assertEqual(path.read_bytes(), bad)
            self.assertEqual(os.listdir(self.folder), [path.name])

    def test_force_alone_means_nothing(self):
        with self.assertRaises(SystemExit):
            self.run_tool('--force')

    def test_write_says_when_frames_no_longer_fit_a_clip(self):
        too_long = dict(frames.MOVES[0], frames=(7, 4, 24))
        original = frames.MOVES[0]
        frames.MOVES[0] = too_long
        self.addCleanup(frames.MOVES.__setitem__, 0, original)
        said = self.run_tool('--write')
        self.assertIn('frames.py has light_1 at 35 ticks and its clip at 34', said)


class Cutscenes(Folder):
    """`cutscene.py`, the key poses a timeline's character track plays (M3 Q3)."""

    def run_cutscene(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cutscene.main(list(args), folder=self.folder)
        return out.getvalue()

    def test_it_writes_each_pose_with_its_own_sidecar_and_again_changes_nothing(self):
        self.run_cutscene('--write')
        for name, id in cutscene.IDS.items():
            with open(os.path.join(self.folder, name + '.keypose.ron.meta')) as f:
                self.assertIn(id, f.read(), name)
            self.assertTrue(os.path.exists(os.path.join(self.folder, name + '.keypose.ron')), name)
        paths = [os.path.join(self.folder, name) for name in os.listdir(self.folder)]
        for path in paths:
            os.utime(path, ns=(1000000000, 1000000000))
        self.run_cutscene('--write')
        self.assertTrue(all(os.stat(path).st_mtime_ns == 1000000000 for path in paths))

    def test_a_rewritten_sidecar_keeps_the_models_it_also_cooks_for(self):
        self.run_cutscene('--write')
        name = next(iter(cutscene.IDS))
        meta = os.path.join(self.folder, name + '.keypose.ron.meta')
        borrowed = self.borrow(meta)
        self.run_cutscene('--write')
        self.assertEqual(self.read(meta), borrowed)

    def test_with_no_flag_it_writes_nothing_and_refuses_what_it_doesnt_know(self):
        self.run_cutscene()
        self.assertEqual(os.listdir(self.folder), [])
        with self.assertRaises(SystemExit):
            self.run_cutscene('--wriet')
        self.assertEqual(os.listdir(self.folder), [])


class OtherWriters(Folder):
    """`hero_reactions.py` and `locomotion.py` write sidecars as `moves.py` does, and keep a borrowing kind's
    `also` the same way (M5 C12): Aster's and Wren's reactions and strides are theirs."""

    def run_main(self, tool, *args):
        argv = sys.argv
        sys.argv = [tool.__name__ + '.py', *args]
        self.addCleanup(setattr, sys, 'argv', argv)
        with contextlib.redirect_stdout(io.StringIO()):
            tool.main()

    def test_a_reaction_s_rewritten_sidecar_keeps_its_also(self):
        out = hero_reactions.OUT
        hero_reactions.OUT = pathlib.Path(self.folder)
        self.addCleanup(setattr, hero_reactions, 'OUT', out)
        self.run_main(hero_reactions, '--write', 'flinch')
        meta = os.path.join(self.folder, 'reaction_flinch.keypose.ron.meta')
        borrowed = self.borrow(meta)
        self.run_main(hero_reactions, '--write', 'flinch')
        self.assertEqual(self.read(meta), borrowed)

    def test_a_new_side_variant_takes_only_its_rows_borrowing_rigs(self):
        self.addCleanup(setattr, hero_reactions, 'OUT', hero_reactions.OUT)
        hero_reactions.OUT = pathlib.Path(self.folder)
        self.run_main(hero_reactions, '--write', 'flinch')
        row = hero_reactions.OUT / 'reaction_flinch.keypose.ron.meta'
        variant = hero_reactions.OUT / 'reaction_flinch_behind.keypose.ron.meta'
        initial = self.read(row)
        borrowed = self.borrow(row)
        row.write_bytes(borrowed.replace('also: [', 'events: [], also: [\n').encode())
        self.run_main(hero_reactions, '--write', 'flinch_behind')
        self.assertEqual(self.read(variant), borrowed.replace(hero_reactions.SOURCES['flinch'],
                                                           hero_reactions.SOURCES['flinch_behind']))
        row.write_bytes(initial.encode())
        with self.assertRaisesRegex(SystemExit, 'match "also"'):
            self.run_main(hero_reactions, '--write', 'flinch_behind')

    def test_a_stride_s_rewritten_sidecar_keeps_its_also(self):
        repo = locomotion.REPO
        locomotion.REPO = self.folder
        self.addCleanup(setattr, locomotion, 'REPO', repo)
        folder = os.path.join(self.folder, 'content/lookdev/character')
        os.makedirs(folder)
        self.run_main(locomotion, '--write', 'walk')
        meta = os.path.join(folder, 'walk.keypose.ron.meta')
        borrowed = self.borrow(meta)
        self.run_main(locomotion, '--write', 'walk')
        self.assertEqual(self.read(meta), borrowed)


if __name__ == '__main__':
    unittest.main()
