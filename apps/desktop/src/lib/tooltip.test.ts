import { describe, expect, it } from 'vitest';
import { placeTooltip } from './tooltip';

const view = { width: 400, height: 300 };
const tip = { width: 80, height: 20 };

describe('placeTooltip', () => {
  it('centres the tooltip below the element', () => {
    // Arrange
    const anchor = { left: 100, top: 50, width: 40, height: 24 };

    // Act
    const place = placeTooltip(anchor, tip, view);

    // Assert
    expect(place).toEqual({ left: 80, top: 80 });
  });

  it('puts it above an element at the bottom of the window', () => {
    // Arrange
    const anchor = { left: 100, top: 260, width: 40, height: 24 };

    // Act
    const place = placeTooltip(anchor, tip, view);

    // Assert
    expect(place.top).toBe(234);
  });

  it('keeps it inside the window at the edges', () => {
    // Arrange
    const left = { left: 0, top: 50, width: 20, height: 24 };
    const right = { left: 390, top: 50, width: 10, height: 24 };

    // Act
    const atLeft = placeTooltip(left, tip, view);
    const atRight = placeTooltip(right, tip, view);

    // Assert
    expect(atLeft.left).toBe(6);
    expect(atRight.left).toBe(314);
  });

  it('stays below when there is no room above either', () => {
    // Arrange: a window shorter than the element and the tooltip together.
    const anchor = { left: 100, top: 4, width: 40, height: 24 };

    // Act
    const place = placeTooltip(anchor, tip, { width: 400, height: 40 });

    // Assert
    expect(place.top).toBe(34);
  });
});
