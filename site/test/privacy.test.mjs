import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const page = read("../src/pages/privacy.astro").replace(/\s+/g, " ");
const listing = read("../../android/fastlane/metadata/android/en-US/full_description.txt").replace(/\s+/g, " ");

test("the privacy page says who is sent a place, and never that nobody is", () => {
  for (const claim of ["not sent anywhere", "no server that the app contacts"]) {
    assert.ok(!page.includes(claim), claim);
  }
  // Each of these is sent a position, a view or the text of a search by code in this repository.
  for (const who of [
    "api.weather.gov",
    "Open-Meteo",
    "NOMADS",
    "Nominatim",
    "Mapbox",
    "route server you chose",
    "relay you host",
    "Google Play services",
    "Google Drive",
    "relay on our own site",
  ]) {
    assert.ok(page.includes(who), who);
  }
});

test("the store listing discloses the same main recipients", () => {
  for (const who of ["National Weather Service", "Open-Meteo", "map provider", "OpenStreetMap", "hookecho.io/privacy"]) {
    assert.ok(listing.includes(who), who);
  }
  assert.ok(!listing.includes("All data comes from public NOAA/NWS feeds"));
  assert.ok(listing.length < 4000, "Play's limit");
});
