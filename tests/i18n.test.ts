import { translations } from '../src/i18n';
import registry from '../src/capabilities.json';
describe('i18n and registry contracts', () => {
  it('has translation key parity', () =>
    expect(Object.keys(translations.es).sort()).toEqual(Object.keys(translations.en).sort()));
  it('has no mojibake markers in translated UI text', () => {
    for (const locale of Object.values(translations)) expect(JSON.stringify(locale)).not.toMatch(/[ÃÂ�]/u);
  });
  it('has exactly 50 unique validated capabilities', () => {
    expect(registry.capabilities).toHaveLength(50);
    expect(new Set(registry.capabilities.map((capability) => capability.id)).size).toBe(50);
    for (const capability of registry.capabilities) {
      expect(capability).toMatchObject({
        id: expect.any(String),
        displayNameKey: expect.any(String),
        category: expect.any(String),
        adapterId: expect.any(String),
      });
      expect(capability.inputFormats.length).toBeGreaterThan(0);
      expect(capability.outputFormats.length).toBeGreaterThan(0);
      expect(capability.optionsSchema).toMatchObject({ type: 'object', additionalProperties: false });
      expect(Object.keys(capability.optionsSchema.properties as object)).not.toHaveLength(0);
      expect(translations.es).toHaveProperty(capability.displayNameKey);
      expect(translations.en).toHaveProperty(capability.displayNameKey);
    }
  });
});
