/**
 * Option builder for the lot form's single-location picker.
 *
 * Rules:
 *   - When the initial location is required, the first row is a disabled
 *     placeholder (`value: ""`) labelled with the localized "select location"
 *     prompt, so an unselected required field shows the prompt instead of the
 *     first real location.
 *   - When the initial location is optional, the first row is the selectable
 *     "no location" choice (`value: ""`) and no placeholder is added.
 *   - Store locations follow in the order given.
 *
 * The module is pure (no Tauri, Svelte, or i18n runtime imports) so the rule
 * can be exercised under Node.
 */

export interface LocationOption {
  value: string;
  label: string;
  disabled?: boolean;
}

export interface LocationChoice {
  readonly id: string;
  readonly name: string;
}

export interface LocationOptionLabels {
  noLocation: string;
  selectLocation: string;
}

export function buildLocationOptions(
  locations: readonly LocationChoice[],
  requireInitialLocation: boolean,
  labels: LocationOptionLabels,
): LocationOption[] {
  const leading: LocationOption[] = requireInitialLocation
    ? [{ value: "", label: labels.selectLocation, disabled: true }]
    : [{ value: "", label: labels.noLocation }];
  return [...leading, ...locations.map((loc) => ({ value: loc.id, label: loc.name }))];
}
