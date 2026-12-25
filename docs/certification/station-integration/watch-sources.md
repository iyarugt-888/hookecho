# Watch radar selection and local warnings

## Offline and delayed data

The tile, panel, radar complication and weather rules read the same snapshot manifest. Each new snapshot records its actual Level 3 code. Readers verify the selected site, product and code in addition to existing position checks. The site follows the same phone, nearest or fixed-site logic as the download. Correlation and hydrometeor classification still use base reflectivity for a numerical strength reading. A legacy manifest without a code requires one successful refresh. Changing a source asks the host to redraw and queues a network-constrained replacement. Offline users can reselect the cached source while its scan remains valid.

The app and worker both fetch NWS point alerts. Only responses for the current point, requested within the past 15 minutes and newer than the last accepted response, can update the warning cache and trigger notifications. Delivery uses current preferences. A newer successful response can withdraw a posted warning. A failed request leaves notifications alone. Android receives the reported expiry as a notification timeout when available. An absent warning or missing radar never establishes safety.

## Reproduction

The integration run passed all 354 Wear OS and 71 phone release unit tests with zero skips.

From the Android directory run the following with SDK 35.

```sh
./gradlew :wear:testReleaseUnitTest :app:testReleaseUnitTest :app:lintDebug
```

- RadarValidityTest covers the bucket code, tilt limits, older manifests, manual pins and presentation-only changes.
- SnapshotSourceTest uses saved settings and a real manifest in Robolectric to change sites, products and tilts offline.
- WarningDeliveryTest exercises out-of-order clear and warning responses, a different point, location disabled, stale and future requests, notification preferences and expiry.
- On a paired device change the phone site, let the relay expire, and check that the next tile request resolves the fallback site. Switch products and turn off networking before refresh. Verify host redraw latency, automatic position expiry, cancellation and reconnection on a real watch. Android may defer redraw and background work.
- Test the phone Quick Settings shortcut with the shade down on API 33 and 34+. Verify one radar activity opens, including on a second tap when it is already running.

These automated checks do not time physical delivery or prove host behavior. The separate Wear OS preview asset size issue remains open.
