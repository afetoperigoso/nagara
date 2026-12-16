vec4 animation(vec2 uv) {
  float visible = umbriel_direction > 0.0 ? umbriel_clamped_progress : 1.0 - umbriel_clamped_progress;
  float offset = 20.0 * (1.0 - visible) / max(1.0, umbriel_size.y);
  vec2 sample_uv = uv + vec2(0.0, offset);
  if (sample_uv.y > 1.0) return vec4(0.0);
  return umbriel_sample(sample_uv) * visible;
}
