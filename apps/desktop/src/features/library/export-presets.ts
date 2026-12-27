// Pure helpers for the export presets of the export dialog (U-21).
import type { ExportOptions, ExportPreset } from '../../shared/ipc';

/** Names are compared without surrounding spaces and without case, as the app's settings do. */
const keyOf = (name: string) => name.trim().toLowerCase();

/** The preset called `name` (spaces and case ignored), or undefined. */
export function findPreset(
  presets: readonly ExportPreset[],
  name: string | null | undefined,
): ExportPreset | undefined {
  if (name == null) return undefined;
  const key = keyOf(name);
  return presets.find((p) => keyOf(p.name) === key);
}

/**
 * The options with what a settings file saved before an option existed leaves out: full size,
 * the `auto` colour choice, the converted picture, no infrared file.
 */
export function withDefaults(options: ExportOptions): ExportOptions {
  return {
    ...options,
    long_edge: options.long_edge ?? null,
    colour: options.colour ?? 'auto',
    content: options.content ?? 'converted',
    negative_ir: options.negative_ir ?? false,
  };
}

/**
 * Whether two sets of options would export the same. Only what reaches the file counts: for a
 * negative that is the infrared choice, the name, the metadata and the folder; for a converted
 * picture everything but the infrared choice, and the JPEG quality only when the format is JPEG.
 * `ignoreFolder` leaves the folder out.
 */
export function sameOptions(
  a: ExportOptions,
  b: ExportOptions,
  { ignoreFolder = false }: { ignoreFolder?: boolean } = {},
): boolean {
  const x = withDefaults(a);
  const y = withDefaults(b);
  const both =
    x.content === y.content &&
    x.template === y.template &&
    x.write_metadata === y.write_metadata &&
    (ignoreFolder || x.dest_dir === y.dest_dir);
  if (!both) return false;
  if (x.content === 'negative') return x.negative_ir === y.negative_ir;
  return (
    x.format === y.format &&
    x.space === y.space &&
    (x.format !== 'jpeg' || x.jpeg_quality === y.jpeg_quality) &&
    x.long_edge === y.long_edge &&
    x.colour === y.colour
  );
}

/**
 * Whether the options shown differ from the preset: a preset without a folder says nothing about
 * the folder, so the folder is not compared then.
 */
export function isModified(options: ExportOptions, preset: ExportPreset): boolean {
  return !sameOptions(options, preset.options, { ignoreFolder: preset.options.dest_dir === '' });
}

/**
 * The options after choosing a preset: all of the preset's, except that a preset without a folder
 * keeps the folder that is already chosen.
 */
export function applyPreset(current: ExportOptions, preset: ExportPreset): ExportOptions {
  return {
    ...withDefaults(preset.options),
    dest_dir: preset.options.dest_dir === '' ? current.dest_dir : preset.options.dest_dir,
  };
}

/** The translation key of what is wrong with a new preset name, or null. */
export function nameProblem(
  name: string,
  presets: readonly ExportPreset[],
): 'export.presets.errors.noName' | 'export.presets.errors.exists' | null {
  if (name.trim() === '') return 'export.presets.errors.noName';
  if (findPreset(presets, name)) return 'export.presets.errors.exists';
  return null;
}
