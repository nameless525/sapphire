"""How far a person's arm and ankle go, in degrees, and how much further a clip may take them.

`tools/sapphire_pipeline/src/physique/limits.rs` owns these: `human` and `ACROBAT` there say what a body's joints
allow, and the cook reports a clip that goes past them. This is the scripts' copy. `test_elbow.py` holds the elbow's
and the wrist's to it. `joint_limits.json` holds the shoulder's and the ankle's: poses, and how far past the cook has
each, which a test on either side reads.
"""
# The wrist toward the palm and the back of the hand, and toward the thumb and the little finger, which is far less.
PALM, BACK, THUMB, LITTLE = 80.0, 70.0, 20.0, 30.0
# The forearm and hand together, turned each way from the middle; the elbow.
TURNED, FOLDED = 80.0, 150.0
# The upper arm from straight out to the side, and turned about itself, the forearm up and down.
SHOULDER_SWING, SHOULDER_UP, SHOULDER_DOWN = 90.0, 90.0, 70.0
# The foot, its toes up and down from square to the shin; its sole turned in and out. No table has it sideways: there it
# is the ragdoll's own cone, which no clip widens.
TOES_UP, TOES_DOWN = 20.0, 50.0
SOLE_IN, SOLE_OUT = 35.0, 15.0
FOOT_ASIDE = 35.0
# A swing's furthest from the middle of where its joint goes, and how far forward of straight out a shoulder's is.
FARTHEST, SHOULDER_AHEAD = 115.0, 15.0
# How far past a person's a clip may go.
ACROBAT = 25.0
