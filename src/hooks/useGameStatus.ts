// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import { EVENT_GAME_PROFILE, gameProfileStatus, onEvent } from "../lib/bridge";
import type { GameStatus } from "../lib/gameProfile";

const IDLE: GameStatus = { active: null, lastForeground: null, detected: [] };

/** The game the tray is running a profile for, kept live. */
export function useGameStatus(): GameStatus {
  const [status, setStatus] = useState<GameStatus>(IDLE);
  useEffect(() => {
    let live = true;
    void gameProfileStatus().then((found) => {
      if (live && found) setStatus(found);
    });
    const off = onEvent<GameStatus>(EVENT_GAME_PROFILE, (next) => {
      if (live) setStatus(next);
    });
    return () => {
      live = false;
      void off.then((stop) => stop());
    };
  }, []);
  return status;
}
