# Vanta Application Conventions

## Identity
- Applications use reverse-domain application IDs.
- App IDs use lowercase ASCII letters, digits, and hyphens only.
- App IDs contain at least two dot-separated components.
- Components cannot be empty or begin/end with a hyphen.
- App IDs are limited to 255 bytes.
- App IDs are stable across releases.
- Application metadata is owned by the application.

## Implementation
- Rust is the default implementation language.
- GTK4 is the current shared UI toolkit.
- Applications use vanta-app-core for shared metadata.
- Applications use vanta-app-ui for shared shell and theme.

## Lifecycle
1. Construct application metadata.
2. Create the GTK application.
3. On activation, construct AppShell.
4. Install the Vanta theme.
5. Populate shell content.
6. Present the window.

## UI
- Use semantic theme classes.
- Do not duplicate shared colors in application CSS.
- Prefer shared shell and widgets over custom implementations.
- Keep content and navigation accessible.
- Keyboard interaction must remain supported.

## Integration
- Applications must provide desktop-entry metadata.
- Applications must integrate with Vanta application discovery.
- Applications must not depend on compositor internals.
- Use public platform interfaces and IPC for OS integration.

## Packaging
- Each application owns its build and package metadata.
- Package names must not be inferred from desktop IDs.
- System-critical applications require explicit protection policy.
- Store catalog inclusion is curated.

## Quality
- Keep UI responsive.
- Avoid blocking the GTK main thread.
- Test application core logic independently of the UI.
- Document external service and permission requirements.
