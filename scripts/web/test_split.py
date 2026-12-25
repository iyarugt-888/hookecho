"""python3 -m unittest discover -s scripts/web -p "test_*.py" """
import unittest

import split


class Names(unittest.TestCase):
    def test_crate_hashes_and_type_arguments_go(self):
        name = r"<alloc\5b46d95d5090e9754d\5d::vec::Vec<u8>\20as\20core\5b7d5f0a2ba6a62c33\5d::fmt::Debug>::fmt"
        self.assertEqual(split.plain(name), "<alloc::vec::Vec<u8> as core::fmt::Debug>::fmt")
        self.assertEqual(split.short(split.plain(name)), "<alloc::vec::Vec as core::fmt::Debug>::fmt")
        self.assertEqual(split.short("core::ptr::read::<fn(u8) -> u8>"), "core::ptr::read")

    def test_escaping_round_trips(self):
        name = "<a[0123456789abcdef]::B as c::D<(u8, &str)>>::e::{closure#0}"
        self.assertNotIn(" ", split.escape(name))
        self.assertEqual(split.unescape(split.escape(name)), name)

    def test_essential_parts_stay_whether_recorded_or_not(self):
        for name in ["egui::ui::Ui::add", "<nexrad_decode::x::Y as core::fmt::Debug>::fmt",
                     "hookecho::ui::alert_panel::show", "wxdata::level2::scan",
                     "core::slice::sort::sort::<wxdata::live_pass::PassKey>", "std::panicking::begin_panic"]:
            self.assertTrue(split.ESSENTIAL.search(name), name)
        for name in ["wxdata::hrrr::fetch", "core::slice::sort::sort::<gribberish::Message>", "wxdata::deliver::x"]:
            self.assertFalse(split.ESSENTIAL.search(name), name)


if __name__ == "__main__":
    unittest.main()
