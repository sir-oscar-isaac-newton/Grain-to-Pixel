/** A number written with this many decimals, as the language writes it. */
export function fixed(language: string, digits: number) {
  const format = new Intl.NumberFormat(language, {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
  return (value: number) => format.format(value);
}
