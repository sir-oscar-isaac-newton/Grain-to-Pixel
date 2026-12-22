import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useUiStore } from '../../app/store';
import { resetStyle, STYLES } from '../../shared/styles/style';
import { expectNoA11yViolations } from '../../test-support';
import { resetFake, state } from '../library/fake-ipc';
import { resetLibraryStore } from '../library/library-store';
import { SettingsView } from './SettingsView';

vi.mock('../../shared/ipc', async () => (await import('../library/fake-ipc')).ipc);

const shown = () => document.documentElement.dataset.style;
const select = () => screen.findByRole('combobox', { name: 'Style' });

describe('the Appearance section of Settings', () => {
  beforeEach(() => {
    resetFake();
    resetStyle();
    resetLibraryStore();
    useUiStore.setState({ view: 'settings', developFrame: null });
  });

  it('offers the three styles under its heading', async () => {
    render(<SettingsView />);
    const style = await select();
    expect(screen.getByRole('heading', { name: 'Appearance' })).toBeInTheDocument();
    expect(
      within(style)
        .getAllByRole('option')
        .map((o) => o.textContent),
    ).toEqual(['Classic dark', 'Classic grey', 'Minilab']);
    expect(style).toHaveValue('classic_dark');
  });

  it('shows and applies the saved style', async () => {
    state.style = 'minilab';
    render(<SettingsView />);
    expect(await select()).toHaveValue('minilab');
    expect(shown()).toBe('minilab');
  });

  it('applies a choice and saves it', async () => {
    const user = userEvent.setup();
    render(<SettingsView />);
    await user.selectOptions(await select(), 'Classic grey');
    expect(shown()).toBe('classic_grey');
    await waitFor(() => expect(state.style).toBe('classic_grey'));
    expect(state.settingsPatches).toEqual([{ style: 'classic_grey' }]);
    expect(await select()).toHaveValue('classic_grey');
    expect(await select()).toBeEnabled();
  });

  it('goes back and says why when saving fails', async () => {
    const user = userEvent.setup();
    state.style = 'minilab';
    render(<SettingsView />);
    const style = await select();
    state.settingsRefused = 'The settings file is read-only.';
    await user.selectOptions(style, 'Classic grey');
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The style could not be saved: The settings file is read-only.',
    );
    expect(style).toHaveValue('minilab');
    expect(shown()).toBe('minilab');

    state.settingsRefused = null;
    await user.selectOptions(style, 'Classic dark');
    await waitFor(() => expect(state.style).toBe('classic_dark'));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it.each(STYLES)('has no accessibility violations in %s', async (name) => {
    state.style = name;
    const { container } = render(<SettingsView />);
    await select();
    expect(shown()).toBe(name);
    await expectNoA11yViolations(container);
  });
});
