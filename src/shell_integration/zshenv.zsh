__halo_nonce="$HALO_NONCE"
builtin unset HALO_NONCE
HALO_OWN_ZDOTDIR="$ZDOTDIR"
ZDOTDIR="$HALO_ZDOTDIR"
[[ -f "$ZDOTDIR/.zshenv" ]] && builtin source "$ZDOTDIR/.zshenv"
HALO_ZDOTDIR="${ZDOTDIR:-$HOME}"
ZDOTDIR="$HALO_OWN_ZDOTDIR"
