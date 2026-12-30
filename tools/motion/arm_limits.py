"""How far a person's arm goes, in degrees, and how much further a clip may take it.

`tools/sapphire_pipeline/src/physique/limits.rs` owns these: `human` and `ACROBAT` there say what a body's joints
allow, and the cook reports a clip that goes past them. This is the scripts' copy, and `test_elbow.py` fails if
the two part.
"""
# The wrist toward the palm and the back of the hand, and toward the thumb and the little finger, which is far less.
PALM, BACK, THUMB, LITTLE = 80.0, 70.0, 20.0, 30.0
# The forearm and hand together, turned each way from the middle; the elbow.
TURNED, FOLDED = 80.0, 150.0
# The upper arm from straight out to the side, and turned about itself, the forearm up and down.
SHOULDER_SWING, SHOULDER_UP, SHOULDER_DOWN = 90.0, 90.0, 70.0
# How far past those a clip may go.
ACROBAT = 25.0
