# A minimal Linux desktop with a real panel, to test the window and the tray icon.
FROM karvon-dev
RUN apt-get update && apt-get install -y --no-install-recommends \
      openbox wmctrl xdotool xfce4-panel xfconf adwaita-icon-theme \
    && rm -rf /var/lib/apt/lists/*
