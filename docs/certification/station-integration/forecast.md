# Point forecast checks

The forecast key now follows the 4-decimal coordinates of the NWS points lookup. Switching to a cached point drops the old forecast and observation receivers and cancels their jobs. A field or period change invalidates a pending GEFS request. The numerical model comparison stops requesting further batches when its receiver disappears. Work already inside a batch can finish.

On phones and in battery saver, opening a point forecast requests the forecast and nearby observation. Use **Compare forecast models** or **Load GEFS ensemble guidance** for additional data. The map's **Models** button still goes directly to the model selector. On the desktop with battery saver off the point models and GEFS still load automatically. Refresh fetches the point forecast and observation again. Model caches keep their own lifetime.

Hourly and daily NWS requests run concurrently. The window waits for both to settle. A usable product survives failure of its sibling. Open-Meteo supplies the forecast when neither NWS product has usable periods. The provider remains visible. When the provider zone is absent from the build, times fall back to labeled UTC. Open-Meteo's offset is used for its own calendar-day names only. Temperature preference applies to observations, hours, days, and GEFS means and spreads. Wind retains its labeled source units.

## Automated checks

```sh
cargo test --locked -p wxdata --lib -- forecast:: openmeteo:: tz::
cargo test --locked -p hookecho --lib -- point_forecast:: point_models:: forecast_window::
cargo test --locked -p wxdata --lib live_london_forecast -- --ignored --nocapture
```

The last test needs live network access. In the cloud the default Rust trust store rejected the proxy certificate. A separate test client with the environment's trusted CA roots used the compiled adapters to read London from Open-Meteo (7 daily, 151 current or upcoming hourly, Europe/London) and Oklahoma City from NWS OUN (14 daily periods, 156 hourly, America/Chicago). These are single responses. Counts depend on time and availability. No certificate settings changed in the shipped clients.

## Device checks still needed

1. Open Station on a phone with network logging. Tap the forecast icon and check the requested location against the map center. Confirm no new point model or GEFS requests until their actions are used. Separate any background radar activity.
2. Visit A, then B, then A from cache before B completes. Repeat with model comparisons, GEFS and the time display set to UTC. Check labels, chart times and values at every step.
3. Simulate a missing hourly response, a daily timeout, a failed observation, a provider outage and recovery. Check the retry and refresh actions, including when a point has partial data.
4. Check touch, scrolling, rotation, Back, accessibility and large text on narrow screens. Record request counts and time to usable weather on a real phone before claiming a speed or battery gain.
