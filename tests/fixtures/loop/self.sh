source ./self.sh
source ./missing.sh
source ./added0.sh
source "$HOME/unknown/$name.sh"
# shellcheck source=./b.sh
. "$somewhere"
# shellcheck source=/dev/null
. "$nowhere"
again=$from_b
echo $again
