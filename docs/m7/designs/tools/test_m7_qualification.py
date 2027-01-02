"""Release windows, assignments, eligibility boundaries and owner coverage."""
from collections import Counter
from copy import deepcopy
import json
import unittest

if __package__:
    from . import m7, m7_work, m7_qualification as q
else:
    import m7
    import m7_work
    import m7_qualification as q


class Qualification(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.index = m7_work.WorkIndex()
        cls.delivery = cls.index.delivery
        cls.plan = q.build(cls.delivery, cls.index.packages)

    def test_published_sources(self):
        manifest = json.loads((m7.D/"m7-manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["qualification"],self.plan)
        self.assertEqual((m7.D/"m7-qualification.md").read_text(encoding="utf-8"),
                         q.render(self.delivery,self.plan))
        self.assertEqual((len(self.index.packages),len(self.delivery["jobs"])),(411,486))
        self.assertEqual((self.delivery["days"], self.delivery["effort"]),(200,3321.5))

    def test_coverage_and_reachability(self):
        gates = self.plan["gates"]
        self.assertTrue(self.plan["planning_only"])
        self.assertEqual(len(gates),20)
        reachable = {}
        for key,g in gates.items():
            self.assertEqual(g["status"],"open")
            self.assertTrue(g["lead"] and g["evidence"])
            reachable[key] = {key}.union(*(reachable[p] for p in g["requires"]))
            for owner in g["packages"]:
                self.assertIn(key,self.plan["owners"][owner]["gates"])
        self.assertEqual(reachable["H.SIGN"],set(gates))
        self.assertIn("PACE",reachable["S.SEAL"])
        self.assertIn("S.SIGN",reachable["H.START"])
        self.assertIn("H.BUILD",reachable["H.SEAL"])
        for wave in "SH":
            for k in ["SEAL","SCRIPT","PLAY","RECALL","ADMIT"]:
                self.assertIn(wave+"."+k,reachable[wave+".READ"])
            self.assertEqual(set(gates[wave+".SIGN"]["requires"]),{wave+".READ",wave+".ANIM"})

    def test_briefs_and_interfaces(self):
        for key,package in self.index.packages.items():
            record = self.index.lookup(key)["qualification"]
            for sid in set(package["scenarios"]) & q.SOURCES.keys():
                self.assertEqual(len(record["supplies"][sid]),2)
                self.assertEqual(record["supplies"],self.plan["owners"][key]["supplies"])
            if record:
                self.assertIn(record["record"],m7_work.render(self.index.lookup(key)))
        self.assertEqual(self.index.lookup("L33.stet_schema")["qualification"]["weeks_after_signed_S"],[1.4,1.5])
        self.assertIsNone(self.index.lookup("R3.mobile")["qualification"])
        self.index.lookup("LC9")["qualification"]["gates"].clear()
        self.assertIn("S.READ",self.index.lookup("LC9")["qualification"]["gates"])

    def test_release_path_and_shifts(self):
        self.assertEqual(self.plan["default_hours"],10)
        self.assertEqual(list(self.plan["cases"]),["10","15","20","24","25"])
        for pace,start in [(10,67.1),(15,57.1),(20,52.1),(24,50.1),(25,49.1)]:
            case = self.plan["cases"][str(pace)]
            self.assertEqual(case["conditional"],pace!=10)
            self.assertEqual(case["other_hours"],10)
            self.assertEqual(case["milestone_weeks"]["H.START"], [start,start+1])
            self.assertEqual(case["milestone_weeks"]["S.SEAL"],[34.9,34.9])
            self.assertEqual(case["h_jobs"]["L36"]["end"],case["milestone_weeks"]["H.SEAL"])
            for i,lag in enumerate((1,2)):
                end = round(200/5+13/5+2*((300+pace-1)//pace+lag),1)
                self.assertEqual(case["release_weeks"][i],end)
                self.assertEqual(case["with_reference_execution"][i],round(end+200/168,2))
                for key,v in case["h_jobs"].items():
                    for field in ("start","end"):
                        delta = (self.delivery["jobs"][key][field]-174.5)/5
                        self.assertAlmostEqual(v[field][i],start+i+delta)
        bad = deepcopy(self.delivery)
        bad["jobs"]["L32"]["start"] -= .5
        with self.assertRaises(ValueError):
            q.path(bad,10)
        for pace in (True,10.0,11,23,30,"15",None):
            with self.assertRaises(ValueError):
                q.appointments(pace)

    def test_independent_reads_and_reduced_staff(self):
        self.assertEqual(self.plan["reserved_reader_hours"],1280)
        self.assertEqual(self.plan["review_hours"],1012)
        self.assertEqual(self.plan["person_hours"],9650)
        self.assertEqual(self.plan["turnaround_hours"],1059.25)
        for stage,pools in self.plan["assignments"].items():
            for choice,pool in pools.items():
                readers = pool["script_readers"]
                self.assertEqual(len(readers),6 if choice=="relief" else (12 if stage=="S" else 24))
                self.assertEqual(len(set(k for a in readers.values() for k in a)),24)
                people = set()
                total = 0
                for pair in pool["human_pairs"]:
                    names = pair["reviewers"]
                    self.assertFalse(people.intersection(names))
                    people.update(names)
                    for k in pair["reading_hours_per_person_by_history_and_week"]:
                        for person in names:
                            self.assertNotIn(k.replace("/campaign/","/script/"),readers.get(person,[]))
                    total += 2*sum(pair["hours_each_by_week"])
                self.assertEqual(total,156 if stage=="S" else 664)
                self.assertTrue(readers.keys() <= people)
                self.assertEqual(len(people), (10 if stage=="S" else 18) if choice=="relief" else (12 if stage=="S" else 28))

    def test_relief_reprices_entire_path(self):
        self.assertEqual((self.plan["window_reader_hours"],self.plan["standby_reader_hours"]),(1056,224))
        for pace,item in self.plan["cases"].items():
            self.assertEqual(item["spare_hours_per_continuity_player"],12 if pace=="24" else 0)
            self.assertEqual(item["backup_interviewer_hours"],29 if int(pace)>=20 else 0)
            for key,alt in item["relief_paths"].items():
                s,h = key.split("_")
                shift = .8 if s=="relief" else 0
                for side in (0,1):
                    self.assertAlmostEqual(alt["release_weeks"][side],item["release_weeks"][side]
                                           +shift+(1.6 if h=="relief" else 0))
                    for k,job in item["h_jobs"].items():
                        self.assertAlmostEqual(alt["h_jobs"][k]["start"][side], job["start"][side]+shift)
                    reserved = sum(self.plan["assignments"][stage][choice]["reserved_hours"]
                                   for stage,choice in alt["reader_rosters"].items())
                    self.assertEqual(alt["standby_reader_hours"]+reserved,1280)
        with self.assertRaises(ValueError):
            q.path(self.delivery,24,"invalid","relief")

    def test_attendance_and_followups(self):
        for pace in q.PACES:
            export = q.appointments(pace)
            self.assertEqual(len(export["waves"]),4)
            for row in export["waves"]:
                long = 0
                for k,slot in row["slots"].items():
                    sessions = slot["sessions"]
                    is_long = "/continuity/" in k
                    long += is_long
                    self.assertLessEqual(max(Counter(t[0] for t in sessions).values()),pace if is_long else 10)
                    w,d,t,_ = sessions[-1]
                    recall = row["interviews"][k][-1]
                    self.assertEqual(recall[:3],[w+row["recall_days"]//7,d,t+60])
                    self.assertEqual(recall[-2:],[30,0])
                self.assertEqual(long,1 if row["stage"]=="S" else 2)
                row.pop("slots")
                row.pop("interviews")
                if pace>=20:
                    self.assertEqual(len(row.pop("protected_recalls")),row["protected_variants"])
            self.assertEqual(export["waves"], self.plan["cases"][str(pace)]["bookings"])

    def test_export_drift_fails_closed(self):
        for data in (q.assignments(),self.plan,q.appointments(20)):
            q.check_saved(json.dumps(data))
        for raw in ('{}','[]','{"kind":"x","kind":"assignments"}','{"kind":"appointments","continuity_hours":25}'):
            with self.assertRaises(ValueError):
                q.check_saved(raw)
        data = q.assignments()
        data["waves"]["H"]["primary"]["human_pairs"][0]["reviewers"] = ["A","A"]
        with self.assertRaises(ValueError):
            q.check_saved(json.dumps(data))
        data = q.appointments(15)
        row = data["waves"][-1]
        next(iter(row["slots"].values()))["sessions"].pop()
        with self.assertRaises(ValueError):
            q.check_saved(json.dumps(data))
        data = deepcopy(self.plan)
        data["gates"]["H.START"]["status"] = "approved"
        with self.assertRaises(ValueError):
            q.check_saved(json.dumps(data))

