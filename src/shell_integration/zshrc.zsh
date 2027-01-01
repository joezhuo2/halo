[[ "$HISTFILE" == "$HALO_OWN_ZDOTDIR/.zsh_history" ]] && HISTFILE="$HALO_ZDOTDIR/.zsh_history"
ZDOTDIR="$HALO_ZDOTDIR"
[[ -f "$ZDOTDIR/.zshrc" ]] && builtin source "$ZDOTDIR/.zshrc"
HALO_ZDOTDIR="$ZDOTDIR"
ZDOTDIR="$HALO_OWN_ZDOTDIR"

__halo_escape() {
    builtin emulate -L zsh
    local s="${1//\\/\\\\}" code hex
    s="${s//;/\\x3b}"
    for code in {1..31} 127; do
        hex=$(( [##16] code ))
        s="${s//${(#)code}/\\x${(l:2::0:)hex}}"
    done
    builtin print -rn -- "$s"
}

__halo_ran=0
__halo_status=0

__halo_save_status() {
    __halo_status=$?
}

__halo_precmd() {
    if (( __halo_ran )); then
        builtin print -rn -- $'\e]633;D;'"$__halo_status"$'\a'
    else
        builtin print -rn -- $'\e]633;D\a'
    fi
    __halo_ran=0
    builtin print -rn -- $'\e]633;P;Cwd='"$(__halo_escape "$PWD");$__halo_nonce"$'\a'
    if [[ "$PS1" != *'633;A'* ]]; then
        PS1=$'%{\e]633;A\a%}'"$PS1"$'%{\e]633;B\a%}'
    fi
}

__halo_preexec() {
    __halo_ran=1
    builtin print -rn -- $'\e]633;E;'"$(__halo_escape "$1");$__halo_nonce"$'\a\e]633;C\a'
}

precmd_functions=(__halo_save_status $precmd_functions __halo_precmd)
preexec_functions+=(__halo_preexec)

[[ -o login ]] || ZDOTDIR="$HALO_ZDOTDIR"
