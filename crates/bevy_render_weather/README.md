# bevy_render_weather

Weather for Bevy 0.20: one state (clear, overcast, drizzle, rain, storm, fog)
that drives rain, wet surfaces, fog, cloud cover, the sun's and the sky's
light, wind and lightning.

```rust
app.add_plugins(WeatherPlugin::default());
commands.spawn((Camera3d::default(), WeatherCamera));
weather.set(WeatherKind::Rain, 30.0);
```

What each part does, how, and what it does not do yet:
[docs/weather.md](../../docs/weather.md).

It builds against unpatched Bevy and needs nothing else of this repository.
