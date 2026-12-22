#!/usr/bin/env python3
"""Offline verification of actual shipped files, not a generator smoke test."""
import hashlib
from pathlib import Path
import sys
import unittest
from itertools import combinations

from PIL import Image, ImageChops, ImageStat

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
from make_covers import catalog

class JacketSet(unittest.TestCase):
    def setUp(self):
        self.items = catalog(ROOT)
        self.art = ROOT / "assets" / "covers"

    def test_exact_id_coverage_and_no_duplicate_bytes(self):
        ids = {x[0] for x in self.items}
        self.assertEqual(ids, {p.stem for p in (ROOT / "assets" / "books").glob("*.json")})
        self.assertEqual(ids, {p.stem for p in self.art.glob("*.jpg")})
        self.assertEqual(len(ids),len({hashlib.sha256(p.read_bytes()).digest()
                                      for p in self.art.glob("*.jpg")}))

    def test_each_jacket_decodes_and_has_visible_illustration_title_and_byline(self):
        for id, *_ in self.items:
            with self.subTest(id=id), Image.open(self.art / (id+".jpg")) as f:
                self.assertEqual(f.format, "JPEG")
                f.load()
                self.assertEqual(f.size, (320,480))
                gray = f.convert("L")
                for name, box in [("plate",(18,49,302,215)),("title",(18,256,302,397)),
                                  ("byline",(18,421,302,447))]:
                    band=gray.crop(box); lo,hi=band.getextrema()
                    self.assertGreater(hi-lo,120,name)
                    self.assertGreater(ImageStat.Stat(band).stddev[0],14,name)

    def test_thumbnails_have_distinct_illustrations_not_just_distinct_titles(self):
        thumbs=[]
        for id,*_ in self.items:
            with Image.open(self.art / (id+".jpg")) as f:
                thumb = f.convert("L").crop((16,48,304,214)).resize((40,24),Image.Resampling.BOX)
                if f.getpixel((1,1))>128: thumb=ImageChops.invert(thumb)
                thumbs.append((id,thumb))
        for (i,a),(j,b) in combinations(thumbs,2):
            self.assertGreater(ImageStat.Stat(ImageChops.difference(a,b)).mean[0],5.0,
                               msg=f"{i} is not distinct from {j} at shelf scale")
if __name__=="__main__":unittest.main()
