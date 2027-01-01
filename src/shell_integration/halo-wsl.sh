dir=$(dirname "$0")
shell=${SHELL:-$(getent passwd "$(id -un)" | cut -d: -f7)}
[ -n "$WSL_DISTRO_NAME" ] && printf '\033]633;P;Distro=%s;%s\007' "$WSL_DISTRO_NAME" "$HALO_NONCE"
case "$shell" in
    */zsh) HALO_ZDOTDIR="${ZDOTDIR:-$HOME}" ZDOTDIR="$dir/zsh" exec "$shell" -l ;;
    */bash) HALO_SHELL_LOGIN=1 exec "$shell" --init-file "$dir/halo.bash" -i ;;
    *) unset HALO_NONCE; exec "${shell:-sh}" -l ;;
esac
