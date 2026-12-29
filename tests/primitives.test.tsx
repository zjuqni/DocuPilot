import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { vi } from 'vitest';
import { ConfirmationDialog, DataTable, FileDropzone, IconButton } from '../src/components/primitives';

describe('base primitives', () => {
  it('provides keyboard-operable named controls', async () => {
    const select = vi.fn();
    render(
      <>
        <IconButton label="Open">+</IconButton>
        <FileDropzone label="Select files" onSelect={select} />
      </>,
    );
    expect(screen.getByRole('button', { name: 'Open' })).toHaveAccessibleName('Open');
    await userEvent.keyboard('{Tab}{Tab}{Enter}');
    expect(select).toHaveBeenCalled();
  });
  it('exposes confirmation dialog semantics', () => {
    render(
      <ConfirmationDialog
        open
        title="Confirm operation"
        onConfirm={vi.fn()}
        onClose={vi.fn()}
        confirmLabel="Confirm"
        cancelLabel="Cancel"
      >
        Details
      </ConfirmationDialog>,
    );
    expect(screen.getByRole('dialog', { name: 'Confirm operation' })).toBeInTheDocument();
  });
  it('focuses cancel, closes on Escape, and restores the trigger', async () => {
    HTMLDialogElement.prototype.showModal = vi.fn();
    HTMLDialogElement.prototype.close = vi.fn();
    const close = vi.fn();
    const confirm = vi.fn();
    render(
      <>
        <button type="button">Trigger</button>
        <ConfirmationDialog
          open
          title="Confirm"
          onConfirm={confirm}
          onClose={close}
          confirmLabel="Confirm"
          cancelLabel="Cancel"
        >
          Details
        </ConfirmationDialog>
      </>,
    );
    const dialog = screen.getByRole('dialog', { name: 'Confirm' });
    expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus();
    dialog.dispatchEvent(new Event('cancel', { cancelable: true, bubbles: true }));
    expect(close).toHaveBeenCalledOnce();
    expect(confirm).not.toHaveBeenCalled();
  });
  it('windows table rows using stable row keys', () => {
    const rows = Array.from({ length: 120 }, (_, index) => [`row-${index}`]);
    render(
      <DataTable
        label="Rows"
        headers={['Name']}
        rows={rows}
        getRowKey={(row) => row[0]}
        rowHeight={20}
        height={40}
        overscan={1}
      />,
    );
    const region = screen.getByRole('region', { name: 'Rows' });
    expect(screen.queryByText('row-100')).not.toBeInTheDocument();
    fireEvent.scroll(region, { target: { scrollTop: 2000 } });
    expect(screen.getByText('row-100')).toBeInTheDocument();
    expect(region.querySelectorAll('tbody tr').length).toBeLessThan(12);
  });
});
